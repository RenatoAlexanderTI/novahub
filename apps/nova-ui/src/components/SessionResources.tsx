import { useState } from "react";
import { ChevronDown } from "lucide-react";

import { focusable } from "../nav";
import { bytes, relative } from "../lib/format";
import { compressedRam, ramHeld } from "../lib/qrx";
import type { Session } from "../lib/types";

const secs = (ms: number | null | undefined) => (ms == null ? null : ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`);
const NA = "No disponible";

/**
 * Cifras de una sesión, agrupadas: memoria, tiempos y proceso. Solo mediciones del agente; lo no
 * medido se dice. La RAM liberada (la que quedó libre en el equipo, medida después) y la memoria
 * comprometida (lo que el juego sigue reteniendo) son cifras distintas y nunca se suman ni mezclan.
 */
export function SessionFigures({ s }: { s: Session }) {
  const live = s.live;
  const suspended = s.state === "SUSPENDED";
  const qr0 = s.tier === "QR0";
  const saved = s.state === "SAVED";
  const held = ramHeld(s);
  const compressed = compressedRam(s);
  const memory: [string, string, string?][] = saved
    ? [
        // En disco no hay proceso: las cifras de cuando estaba en marcha no describen nada actual.
        ["En disco", s.checkpoint ? bytes(s.checkpoint.bytes) : NA, "archivo de estado comprobado"],
        ["RAM retenida", "Ninguna", "el emulador se cerró"],
        ["VRAM retenida", "Ninguna"],
      ]
    : [
        ["RAM ocupada", held != null ? bytes(held) : qr0 ? "No se lee (anticheat)" : NA, suspended && compressed ? `${bytes(compressed)} comprimidos por Windows` : suspended ? undefined : "ahora"],
      ];
  if (suspended) memory.push(["RAM liberada", ...ramFreed(s)]);
  if (!saved) memory.push(["Memoria comprometida", live?.commit != null ? bytes(live.commit) : s.committed_bytes != null ? bytes(s.committed_bytes) : NA, suspended ? "sigue retenida" : undefined]);
  if (!saved) memory.push(["VRAM dedicada", live?.vram_dedicated != null ? bytes(live.vram_dedicated) : NA, suspended ? "sigue retenida" : undefined]);
  if (!saved) memory.push(["VRAM compartida", live?.gpu_shared != null ? bytes(live.gpu_shared) : NA]);

  const times: [string, string, string?][] = [];
  if (s.captured_at && (suspended || s.state === "SAVED")) times.push([saved ? "Guardado" : "Suspendido", relative(s.captured_at)]);
  times.push([saved ? "Tiempo de guardado" : "Tiempo de suspensión", secs(s.suspend_ms) ?? NA, saved ? "hasta comprobar el archivo" : "lo que tardó en congelarse"]);
  times.push(["Última reanudación", secs(s.resume_ms) ?? NA, s.last_resumed_at ? relative(s.last_resumed_at).toLowerCase() : undefined]);
  if (s.resume_median_ms != null) times.push(["Reanudación habitual", secs(s.resume_median_ms)!, "mediana medida"]);

  const proc: [string, string, string?][] = [
    ["CPU", suspended ? (live?.cpu_ms_while_suspended != null ? `${live.cpu_ms_while_suspended} ms` : NA) : NA, suspended ? "desde que se suspendió" : "solo se mide en suspensión"],
    ["Procesos", s.processes.length ? String(s.processes.length) : NA],
  ];
  if (s.tier === "QR1") proc.push(["Modo", s.deep ? "Profunda" : "Ligera", s.deep ? "working set recortado" : "sin recorte de RAM"]);

  const group = (title: string, rows: [string, string, string?][]) => (
    <section className="figs__group" aria-label={title}>
      <h3 className="figs__title">{title}</h3>
      <dl className="figs__list">
        {rows.map(([k, v, sub]) => (
          <div key={k} className={v === NA || v.startsWith("No ") ? "is-na" : undefined}>
            <dt>{k}</dt>
            <dd className="num">{v}</dd>
            {sub && <dd className="figs__sub">{sub}</dd>}
          </div>
        ))}
      </dl>
    </section>
  );
  return (
    <div className="figs">
      {group(saved ? "Espacio" : "Memoria", memory)}
      {group("Tiempos", times)}
      {!saved && group("Proceso", proc)}
    </div>
  );
}

/** Segundos que puede tardar el agente en medir la RAM liberada (nova-engine, ram_check). */
const MEASURING_S = 15;

function ramFreed(s: Session): [string, string?] {
  const freed = s.resident_ram_freed_bytes;
  if (freed != null) return [bytes(freed), s.private_ws_before != null ? `de ${bytes(s.private_ws_before)} que usaba` : undefined];
  if (!s.deep) return ["No se recortó", "suspensión ligera"];
  if (s.captured_at && Date.now() / 1000 - s.captured_at < MEASURING_S) return ["Midiendo…"];
  return ["No medida"];
}

/** Detalle técnico completo (desplegable navegable con el mando). */
export function ResourceDetails({ s }: { s: Session }) {
  const [open, setOpen] = useState(false);
  const live = s.live;
  const displaced = s.state === "SUSPENDED" && s.vram_bytes != null && live?.vram_dedicated != null && live.vram_dedicated < s.vram_bytes ? s.vram_bytes - live.vram_dedicated : null;
  const rows: [string, string][] = [];
  const add = (k: string, v: string | null) => v != null && rows.push([k, v]);
  if (s.state === "SUSPENDED") {
    add("RAM residente antes de suspender", s.working_set_bytes != null ? bytes(s.working_set_bytes) : NA);
    add("Privado antes → después del recorte", s.private_ws_before != null && s.private_ws_after != null ? `${bytes(s.private_ws_before)} → ${bytes(s.private_ws_after)}` : NA);
    add("RAM residente ahora", live?.working_set != null ? bytes(live.working_set) : NA);
    add("VRAM al suspender", s.vram_bytes != null ? bytes(s.vram_bytes) : null);
  }
  if (s.state !== "SAVED") add("Working set privado ahora", live?.private_ws != null ? bytes(live.private_ws) : s.tier === "QR0" ? null : NA);
  return (
    <div className={`techdetails${open ? " is-open" : ""}`}>
      <button type="button" className="techdetails__toggle" aria-expanded={open} onClick={() => setOpen((v) => !v)} {...focusable("item", `tech:${s.id}`)}>
        <ChevronDown size={18} aria-hidden />
        Detalles técnicos
      </button>
      {open && (
        <div className="techdetails__body">
          {rows.length > 0 && (
            <dl className="techdetails__grid">
              {rows.map(([k, v]) => (
                <div key={k}>
                  <dt>{k}</dt>
                  <dd className="num">{v}</dd>
                </div>
              ))}
            </dl>
          )}
          <p className="techdetails__note">
            {s.tier === "QRE"
              ? "Guardada en disco: el emulador se cerró, así que su RAM y su VRAM se liberaron de verdad."
              : "Un juego suspendido conserva su memoria comprometida y sus recursos de GPU: Windows no permite que otro programa se los quite. NOVA pide a Windows que saque sus datos de la RAM, pero Windows suele guardarlos comprimidos en la propia RAM mientras quede sitio. Por eso la RAM liberada se mide unos segundos después y es menor que la que usaba el juego. Para liberarla toda hay que cerrarlo."}
            {displaced != null && ` Windows desplazó ${bytes(displaced)} de su VRAM a memoria compartida porque otro proceso la necesitó: ese espacio de la tarjeta quedó libre, pero el juego sigue reteniendo esos datos en RAM.`}
          </p>
        </div>
      )}
    </div>
  );
}
