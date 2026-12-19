// QR-X en la interfaz: los nombres y textos del motor, y los datos de un juego (`qrx_game`).
//
// Regla: aquí no se deduce nada. El mecanismo, la persistencia y lo que sobrevive los dice NOVA
// Agent; esta capa solo los traduce a palabras. Un juego en memoria nunca se presenta como guardado.

import { useCallback, useEffect, useState } from "react";

import { bytes } from "./format";
import { NovaError, onAgentEvent, request } from "./transport";
import type { EnvironmentChange, QrxFaultKind, QrxGame, QrxMechanism, ResumeHealth, S4Level, Session, SurvivesKind } from "./types";

export type MechanismTone = "mem" | "disk" | "none";

export const MECHANISM: Record<QrxMechanism, { label: string; short: string; tone: MechanismTone; explain: string }> = {
  QR1: {
    label: "En memoria",
    short: "RAM",
    tone: "mem",
    explain: "El juego está congelado en la RAM. Vuelve al instante; se pierde si apagas o reinicias el equipo.",
  },
  QR1_S4: {
    label: "En memoria, conservado al hibernar",
    short: "RAM + hibernación",
    tone: "mem",
    explain: "Windows guardó la memoria entera al hibernar y el juego siguió siendo el mismo proceso. Sigue en la RAM: apagar o reiniciar lo cierra.",
  },
  QRE: {
    label: "Guardado en disco",
    short: "Disco",
    tone: "disk",
    explain: "El emulador guardó la partida en un archivo comprobado. No ocupa memoria y sobrevive a apagar y reiniciar.",
  },
  QR0: {
    label: "Sin Quick Resume",
    short: "Sin guardar",
    tone: "none",
    explain: "NOVA lo abre y lo sigue, pero no lo congela.",
  },
};

export function mechanismOf(s: Pick<Session, "tier" | "qrx">): QrxMechanism {
  return s.qrx?.mechanism ?? s.tier;
}

/** Un juego en marcha no está conservado todavía: se dice qué pasará al suspenderlo. */
export function keepText(s: Pick<Session, "tier" | "qrx" | "state">): string {
  const m = mechanismOf(s);
  if (s.state === "SUSPENDED" || s.state === "SAVED" || m === "QR0") return MECHANISM[m].label;
  return MECHANISM[m].tone === "disk" ? "Se guardará en disco" : "Quedará en memoria";
}

/** Lo que se comprueba en cada situación, en el orden en que le pasa al usuario. */
export const SURVIVES: { id: SurvivesKind; label: string }[] = [
  { id: "SWITCH", label: "Cambiar de juego" },
  { id: "SLEEP", label: "Suspender Windows" },
  { id: "HIBERNATE", label: "Hibernar" },
  { id: "SHUTDOWN", label: "Apagar o reiniciar" },
];

export const FAULT_TEXT: Record<QrxFaultKind, { title: string; text: string }> = {
  SUSPEND_FAILED: {
    title: "La última suspensión no se completó",
    text: "NOVA la canceló y dejó el juego en marcha. Puedes volver a intentarlo o cerrarlo con normalidad.",
  },
  RECOVERY_REQUIRED: {
    title: "El juego no ha vuelto del todo",
    text: "Su proceso existe, pero la ventana no aparece o no responde. Prueba a traerlo al frente; si no reacciona, ciérralo.",
  },
};

export const HEALTH_TEXT: Record<ResumeHealth, string> = {
  HEALTHY: "Comprobado al volver: proceso, ventana, respuesta e imagen.",
  UNCONFIRMED: "Volvió sin fallos, pero no se pudo comprobar todo (un menú quieto no dibuja).",
  NOT_RESPONDING: "Al volver, la ventana no respondía.",
  NO_WINDOW: "Al volver, no apareció su ventana.",
  GONE: "Al volver, su proceso ya no existía.",
};

export const S4_TEXT: Record<S4Level, string> = {
  UNTESTED: "Sin probar con hibernación",
  IN_PROGRESS: "En pruebas con hibernación",
  VALIDATED: "Validado con hibernación",
  FAILED: "Falló al volver de una hibernación",
};

/** Cambios del entorno, en una lista legible para el diálogo. */
export function changesText(changes: EnvironmentChange[]): string {
  return changes.map((c) => `• ${c.message}`).join("\n");
}

/** Datos de un error `ENVIRONMENT_MISMATCH`, o `null` si es otro error. */
export function mismatchOf(e: unknown): { changes: EnvironmentChange[]; canAccept: boolean } | null {
  if (!(e instanceof NovaError) || e.code !== "ENVIRONMENT_MISMATCH") return null;
  const d = (e.data ?? {}) as { changes?: EnvironmentChange[]; can_accept?: boolean };
  return { changes: d.changes ?? [], canAccept: d.can_accept === true };
}

/** Lo que se recortó de un juego suspendido y Windows conservaba comprimido en la RAM al medirlo. */
export function compressedRam(s: Session): number | null {
  if (s.state !== "SUSPENDED" || s.resident_ram_freed_bytes == null || s.private_ws_before == null || s.private_ws_after == null) return null;
  return Math.max(0, s.private_ws_before - s.private_ws_after - s.resident_ram_freed_bytes);
}

/**
 * RAM física que ocupa una sesión. En un juego suspendido, la residente más la comprimida: la
 * residente sola daría casi cero y parecería que no ocupa nada. `null`: no medida (todavía).
 */
export function ramHeld(s: Session): number | null {
  const resident = s.live?.working_set ?? null;
  if (resident == null || s.state !== "SUSPENDED" || !s.deep) return resident;
  const compressed = compressedRam(s);
  return compressed == null ? null : resident + compressed;
}

/** RAM y VRAM que retiene una sesión, con su texto de «no medido». */
export function retained(s: Session): { ram: string; vram: string; disk: string | null } {
  if (s.state === "SAVED") return { ram: "ninguna", vram: "ninguna", disk: s.checkpoint ? bytes(s.checkpoint.bytes) : null };
  const ram = ramHeld(s);
  return {
    ram: ram != null ? bytes(ram) : "no medida",
    vram: s.live?.vram_dedicated != null ? bytes(s.live.vram_dedicated) : "no medida",
    disk: null,
  };
}

/** Datos de QR-X de un juego; se recargan cuando el agente avisa de un cambio. */
export function useQrxGame(gameId: string | null | undefined, refreshKey = ""): { data: QrxGame | null; error: string | null; reload: () => void } {
  const [data, setData] = useState<QrxGame | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(() => {
    if (!gameId) return;
    request<QrxGame>({ method: "qrx_game", params: { game_id: gameId } })
      .then((d) => {
        setData(d);
        setError(null);
      })
      .catch((e) => setError((e as Error).message));
  }, [gameId]);
  useEffect(() => {
    setData((d) => (d?.game_id === gameId ? d : null));
    reload();
  }, [gameId, refreshKey, reload]);
  useEffect(
    () =>
      onAgentEvent((ev) => {
        if (ev.kind === "qrx_changed" && ev.game_id === gameId) reload();
      }),
    [gameId, reload],
  );
  return { data: data?.game_id === gameId ? data : null, error, reload };
}
