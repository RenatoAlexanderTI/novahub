import { useEffect, useState } from "react";
// Transporte hacia NOVA Agent.
// - En la app (Tauri): comando `nova_request` + eventos `nova://event` + protocolo `nova-art`.
// - En un navegador (solo desarrollo): nova-devbridge vía /rpc, /events y /art.

import type { ApiError, ArtworkKind, NovaEvent, NovaRequest } from "./types";

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export class NovaError extends Error {
  code: string;
  data: ApiError["data"];
  constructor(e: ApiError) {
    super(e.message);
    this.code = e.code;
    this.data = e.data;
  }
}

export async function request<T>(req: NovaRequest): Promise<T> {
  if (isTauri) {
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<T>("nova_request", { request: req });
    } catch (e) {
      throw new NovaError(normalize(e));
    }
  }
  let res: Response;
  try {
    res = await fetch("/rpc", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(req),
    });
  } catch (e) {
    throw new NovaError({ code: "DEV_SERVER_UNAVAILABLE", message: `El servidor de Vite no responde: ${(e as Error).message}` });
  }
  if (res.status === 502 || res.status === 503 || res.status === 504) {
    // Vite no pudo hablar con nova-devbridge (el puente HTTP de desarrollo en 127.0.0.1:5174).
    throw new NovaError({
      code: "DEVBRIDGE_UNAVAILABLE",
      message: `nova-devbridge no responde en 127.0.0.1:5174 (HTTP ${res.status}). En el navegador inicia la UI con «npm run dev:browser»; dentro de la app Tauri no se usa este puerto.`,
    });
  }
  if (!res.ok) {
    const text = await res.text().catch(() => "");
    throw new NovaError({ code: "HTTP_" + res.status, message: `/rpc respondió HTTP ${res.status}: ${text.slice(0, 300)}` });
  }
  const body = (await res.json()) as { ok?: T; error?: ApiError };
  if (body.error) throw new NovaError(body.error);
  return body.ok as T;
}

function normalize(e: unknown): ApiError {
  if (e && typeof e === "object" && "message" in e) {
    const o = e as { code?: string; message: string; data?: ApiError["data"] };
    return { code: o.code ?? "UNKNOWN", message: o.message, data: o.data };
  }
  return { code: "UNKNOWN", message: String(e) };
}

/** Suscripción a eventos del agente. Devuelve la función para cancelarla. */
export function onAgentEvent(cb: (e: NovaEvent) => void, onConnection?: (connected: boolean, error: string | null) => void): () => void {
  if (isTauri) {
    let unlisten: Array<() => void> = [];
    let cancelled = false;
    import("@tauri-apps/api/event").then(async ({ listen }) => {
      const a = await listen<NovaEvent>("nova://event", (ev) => cb(ev.payload));
      const b = await listen<{ connected: boolean; error: string | null }>("nova://agent", (ev) =>
        onConnection?.(ev.payload.connected, ev.payload.error),
      );
      unlisten = [a, b];
      if (cancelled) unlisten.forEach((u) => u());
    });
    return () => {
      cancelled = true;
      unlisten.forEach((u) => u());
    };
  }
  const es = new EventSource("/events");
  es.onmessage = (m) => {
    try {
      cb(JSON.parse(m.data) as NovaEvent);
    } catch {
      /* mensaje inválido: se ignora */
    }
  };
  es.onopen = () => onConnection?.(true, null);
  es.onerror = () => onConnection?.(false, "Se perdió la conexión de eventos con nova-devbridge (/events).");
  return () => es.close();
}

/** Estado de la conexión con el agente según la capa nativa (solo en la app). */
export async function agentStatus(): Promise<{ connected: boolean; error: string | null } | null> {
  if (!isTauri) return null;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke("nova_agent_status");
}

/** URL de una imagen local servida por el agente. `version` invalida la caché al cambiar. */
export function artUrl(id: string, kind: ArtworkKind, version: string): string {
  const v = encodeURIComponent(version);
  if (isTauri) {
    const isWindows = navigator.userAgent.includes("Windows");
    const base = isWindows ? "http://nova-art.localhost" : "nova-art://localhost";
    return `${base}/${encodeURIComponent(id)}/${kind}?v=${v}`;
  }
  return `/art/${encodeURIComponent(id)}/${kind}?v=${v}`;
}

/** Selector de archivos nativo. Solo existe dentro de la app. */
export const canPickFiles = isTauri;

export async function pickFile(opts: { title: string; filters?: { name: string; extensions: string[] }[]; directory?: boolean }): Promise<string | null> {
  if (!isTauri) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ title: opts.title, filters: opts.filters, directory: opts.directory ?? false, multiple: false });
  return typeof r === "string" ? r : null;
}

export const windowControls = {
  available: isTauri,
  async minimize() {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().minimize();
  },
  async toggleMaximize() {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().toggleMaximize();
  },
  async close() {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().close();
  },
  /** Alterna la pantalla completa (sin bordes) de la ventana principal. Devuelve el estado nuevo. */
  async toggleFullscreen(): Promise<boolean> {
    if (!isTauri) {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await document.documentElement.requestFullscreen();
      return !!document.fullscreenElement;
    }
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<boolean>("main_fullscreen", { on: null });
  },
  async isFullscreen(): Promise<boolean> {
    if (!isTauri) return !!document.fullscreenElement;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    return getCurrentWindow().isFullscreen();
  },
  /** Preferencia «abrir NOVA HUB en pantalla completa» (la lee la capa nativa al arrancar). */
  async startFullscreen(on?: boolean): Promise<boolean> {
    if (!isTauri) return true;
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<boolean>("ui_start_fullscreen", { on: on ?? null });
  },
};

/** Estado de pantalla completa de la ventana principal (se actualiza con F11 o el botón). */
export function useFullscreen(): boolean {
  const [on, setOn] = useState(false);
  useEffect(() => {
    let alive = true;
    void windowControls.isFullscreen().then((v) => alive && setOn(v));
    const off = onNative<boolean>("nova://fullscreen", setOn);
    const onDoc = () => setOn(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", onDoc);
    return () => {
      alive = false;
      off();
      document.removeEventListener("fullscreenchange", onDoc);
    };
  }, []);
  return on;
}

/** Escucha un evento propio de la capa nativa (`switcher://open`, `nova://navigate`…). */
export function onNative<T>(name: string, cb: (payload: T) => void): () => void {
  if (!isTauri) return () => {};
  let un: (() => void) | null = null;
  let cancelled = false;
  import("@tauri-apps/api/event").then(async ({ listen }) => {
    un = await listen<T>(name, (e) => cb(e.payload));
    if (cancelled) un();
  });
  return () => {
    cancelled = true;
    un?.();
  };
}

/** Como `onNative`, pero espera a que la escucha esté registrada antes de resolver. */
export async function onNativeReady<T>(name: string, cb: (payload: T) => void): Promise<() => void> {
  if (!isTauri) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<T>(name, (e) => cb(e.payload));
}

/** Ventanas de NOVA: Switcher y principal. */
export const shell = {
  /** El Switcher está montado y escuchando. Devuelve si debe abrirse ya. */
  async switcherReady(): Promise<boolean> {
    if (!isTauri) return true;
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<boolean>("switcher_ready");
  },
  async hideSwitcher() {
    if (!isTauri) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("switcher_hide");
  },
  async showSwitcher() {
    if (!isTauri) {
      await request({ method: "switcher_show" });
      return;
    }
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("switcher_show");
  },
  async showMain(route?: string) {
    if (!isTauri) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("main_show", { route: route ?? null });
  },
};
