import { AlertTriangle, Check, CircleSlash, HardDrive, MemoryStick, X } from "lucide-react";

import { FAULT_TEXT, HEALTH_TEXT, MECHANISM, SURVIVES, keepText, mechanismOf } from "../../lib/qrx";
import { continuityNote, persistenceNote } from "../../lib/sessions";
import { relative } from "../../lib/format";
import type { QrxMechanism, Session, SurvivesKind } from "../../lib/types";

/**
 * Cómo se conserva la partida. Tres señales a la vez (icono, color y texto) para que un juego en
 * memoria no se confunda nunca con uno guardado en disco.
 */
export function MechanismTag({ mechanism, size = "md" }: { mechanism: QrxMechanism; size?: "sm" | "md" }) {
  const m = MECHANISM[mechanism];
  const Icon = m.tone === "disk" ? HardDrive : m.tone === "mem" ? MemoryStick : CircleSlash;
  return (
    <span className={`mech mech--${m.tone} mech--${size}`} title={m.explain}>
      <Icon aria-hidden />
      {size === "sm" ? (mechanism === "QR1_S4" ? "En memoria, tras hibernar" : m.label) : m.label}
    </span>
  );
}

/**
 * El mecanismo de una sesión. Un juego en marcha todavía no está conservado en ningún sitio: se dice
 * qué pasará al suspenderlo, sin darlo por hecho.
 */
export function SessionMechanism({ s, size = "md" }: { s: Session; size?: "sm" | "md" }) {
  const mechanism = mechanismOf(s);
  if (s.state === "SUSPENDED" || s.state === "SAVED" || mechanism === "QR0") return <MechanismTag mechanism={mechanism} size={size} />;
  const disk = MECHANISM[mechanism].tone === "disk";
  const Icon = disk ? HardDrive : MemoryStick;
  return (
    <span className={`mech mech--none mech--${size}`} title={MECHANISM[mechanism].explain}>
      <Icon aria-hidden />
      {keepText(s)}
    </span>
  );
}

/** Qué aguanta la partida tal como está ahora. Lo dice el motor, no la interfaz. */
export function SurvivalList({ survives }: { survives: SurvivesKind[] }) {
  return (
    <ul className="survive" aria-label="Qué aguanta esta partida">
      {SURVIVES.map((x) => {
        const ok = survives.includes(x.id);
        return (
          <li key={x.id} className={ok ? "is-yes" : "is-no"}>
            {ok ? <Check aria-hidden /> : <X aria-hidden />}
            <span>{x.label}</span>
            <span className="sr-only">{ok ? ": se conserva" : ": se pierde"}</span>
          </li>
        );
      })}
    </ul>
  );
}

/** Avisos de la sesión: fallos, cambios del entorno y la última comprobación. Solo lo que exista. */
export function SessionNotes({ s }: { s: Session }) {
  const q = s.qrx;
  const fault = s.fault ? FAULT_TEXT[s.fault] : null;
  const env = q?.environment;
  const envBad = env && (env.status === "CHANGED" || env.status === "INCOMPATIBLE") ? env : null;
  const note = s.recover_note ?? s.detail;
  const continuity = continuityNote(s);
  return (
    <div className="snotes">
      {fault && (
        <div className="snote snote--bad" role="alert">
          <AlertTriangle aria-hidden />
          <div>
            <strong>{fault.title}</strong>
            <p>{fault.text}</p>
            {s.detail && <p className="snote__detail">{s.detail}</p>}
          </div>
        </div>
      )}
      {envBad && (
        <div className={`snote ${envBad.status === "INCOMPATIBLE" ? "snote--bad" : "snote--warn"}`}>
          <AlertTriangle aria-hidden />
          <div>
            <strong>{envBad.status === "INCOMPATIBLE" ? "Este estado ya no se puede cargar" : "Algo cambió desde que se guardó"}</strong>
            {envBad.changes.map((c) => (
              <p key={c.what + c.message}>{c.message}</p>
            ))}
          </div>
        </div>
      )}
      {!fault && note && !envBad && (
        <div className="snote snote--warn">
          <AlertTriangle aria-hidden />
          <div>
            <p>{note}</p>
          </div>
        </div>
      )}
      {!s.game_installed && s.state !== "RUNNING" && (
        <div className="snote snote--warn">
          <AlertTriangle aria-hidden />
          <div>
            <p>El juego ya no está instalado o no está en la biblioteca.</p>
          </div>
        </div>
      )}
      <p className="snotes__text">{persistenceNote(s)}</p>
      {continuity && <p className="snotes__text">{continuity}</p>}
      {q?.health && s.state === "RUNNING" && (
        <p className={`snotes__text${["HEALTHY", "UNCONFIRMED"].includes(q.health.health) ? "" : " snotes__text--bad"}`}>
          {HEALTH_TEXT[q.health.health]} {relative(q.health.at)}.
        </p>
      )}
      {s.state === "SUSPENDED" && (s.hidden_windows?.length ?? 0) > 0 && (
        <p className="snotes__text">
          Oculto de Alt+Tab y de la barra de tareas ({s.hidden_windows!.length} {s.hidden_windows!.length === 1 ? "ventana" : "ventanas"}).
        </p>
      )}
    </div>
  );
}
