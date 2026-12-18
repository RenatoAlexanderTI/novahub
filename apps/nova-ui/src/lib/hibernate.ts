import { NovaError, request } from "./transport";

/**
 * Primer paso de «Hibernar»: el agente devuelve lo que se conserva (`CONFIRM_HIBERNATE`) con sus
 * propias palabras, o el motivo por el que ahora no se puede. Nunca hiberna sin confirmación.
 */
export async function hibernatePrompt(): Promise<{ ok: true; message: string } | { ok: false; message: string }> {
  try {
    // Sin `confirm` el agente no hiberna: solo explica. Una respuesta correcta sería un error de protocolo.
    await request({ method: "system_hibernate", params: { confirm: false } });
    return { ok: false, message: "NOVA Agent respondió sin pedir confirmación; no se hiberna." };
  } catch (e) {
    if (e instanceof NovaError && e.code === "CONFIRM_HIBERNATE") return { ok: true, message: e.message };
    return { ok: false, message: e instanceof Error ? e.message : String(e) };
  }
}

/** Segundo paso, ya confirmado: el agente responde y Windows hiberna un instante después. */
export async function hibernateNow(): Promise<void> {
  await request({ method: "system_hibernate", params: { confirm: true } });
}
