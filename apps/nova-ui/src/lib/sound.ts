// NOVA Sound: efectos originales (public/sounds, generados por scripts/sound/make_nova_sounds.py).
//
// - Web Audio con búferes precargados y decodificados una sola vez: latencia mínima.
// - Categorías que se pueden apagar por separado y volumen general / de interfaz.
// - La navegación rápida no amontona sonidos: cada voz de navegación corta a la anterior y hay
//   un intervalo mínimo entre ticks; los movimientos alternan tres variantes para no repetirse.

import { getPrefs } from "./prefs";

export type SoundName =
  | "move"
  | "card"
  | "section"
  | "tab"
  | "select"
  | "confirm"
  | "back"
  | "menu-open"
  | "menu-close"
  | "panel"
  | "qr-suspend"
  | "qr-suspended"
  | "qr-resume"
  | "qr-resumed"
  | "qr-error"
  | "qr-closed"
  | "qr-memory"
  | "startup"
  | "game-enter"
  | "game-start"
  | "sw-open"
  | "sw-close"
  | "game-switch"
  | "home-return"
  | "transition-error";

type Category = "navigation" | "actions" | "quickResume" | "startup";

const CATEGORY: Record<SoundName, Category> = {
  move: "navigation",
  card: "navigation",
  section: "navigation",
  tab: "navigation",
  back: "navigation",
  select: "actions",
  confirm: "actions",
  "menu-open": "actions",
  "menu-close": "actions",
  panel: "actions",
  "qr-suspend": "quickResume",
  "qr-suspended": "quickResume",
  "qr-resume": "quickResume",
  "qr-resumed": "quickResume",
  "qr-error": "quickResume",
  "qr-closed": "quickResume",
  "qr-memory": "quickResume",
  startup: "startup",
  "game-enter": "actions",
  "game-start": "actions",
  "sw-open": "actions",
  "sw-close": "actions",
  "game-switch": "actions",
  "home-return": "actions",
  "transition-error": "actions",
};

const FILES: Record<string, string> = {
  "move-1": "nav-move-1",
  "move-2": "nav-move-2",
  "move-3": "nav-move-3",
  card: "nav-card",
  section: "nav-section",
  tab: "nav-tab",
  back: "back",
  select: "select",
  confirm: "confirm",
  "menu-open": "menu-open",
  "menu-close": "menu-close",
  panel: "panel",
  "qr-suspend": "qr-suspend",
  "qr-suspended": "qr-suspended",
  "qr-resume": "qr-resume",
  "qr-resumed": "qr-resumed",
  "qr-error": "qr-error",
  "qr-closed": "qr-closed",
  "qr-memory": "qr-memory",
  startup: "startup",
  "game-enter": "game-enter",
  "game-start": "game-start",
  "sw-open": "sw-open",
  "sw-close": "sw-close",
  "game-switch": "game-switch",
  "home-return": "home-return",
  "transition-error": "transition-error",
};

let ctx: AudioContext | null = null;
let out: GainNode | null = null;
const buffers = new Map<string, AudioBuffer>();
let loading: Promise<void> | null = null;
let navVoice: AudioBufferSourceNode | null = null;
let lastNav = 0;
let moveIx = 0;

function context(): AudioContext | null {
  if (ctx) return ctx;
  try {
    ctx = new AudioContext({ latencyHint: "interactive" });
    out = ctx.createGain();
    out.connect(ctx.destination);
  } catch {
    ctx = null;
  }
  return ctx;
}

/** Descarga y decodifica todos los efectos (una vez). Se llama al arrancar. */
export function preloadSounds(): Promise<void> {
  if (loading) return loading;
  const c = context();
  if (!c) return Promise.resolve();
  loading = Promise.all(
    Object.entries(FILES).map(async ([key, file]) => {
      try {
        const res = await fetch(`/sounds/${file}.wav`);
        if (!res.ok) return;
        buffers.set(key, await c.decodeAudioData(await res.arrayBuffer()));
      } catch {
        /* un efecto que no carga simplemente no suena */
      }
    }),
  ).then(() => undefined);
  return loading;
}

function allowed(name: SoundName): boolean {
  const s = getPrefs().sound;
  if (!s.enabled || s.master <= 0) return false;
  return s[CATEGORY[name]];
}

/** Reproduce un efecto. Silencioso si su categoría está apagada o el audio no está disponible. */
export function play(name: SoundName) {
  if (!allowed(name)) return;
  const c = context();
  if (!c || !out) return;
  if (c.state === "suspended") void c.resume();
  const cat = CATEGORY[name];
  const now = performance.now();
  if (cat === "navigation") {
    // Navegación rápida: como mucho un tick cada 45 ms, y cada uno corta al anterior.
    if (now - lastNav < 45) return;
    lastNav = now;
  }
  const key = name === "move" ? `move-${(moveIx++ % 3) + 1}` : name;
  const buf = buffers.get(key);
  if (!buf) {
    void preloadSounds();
    return;
  }
  const s = getPrefs().sound;
  const src = c.createBufferSource();
  src.buffer = buf;
  const g = c.createGain();
  g.gain.value = s.master * (cat === "navigation" || cat === "actions" ? s.ui : 1);
  src.connect(g).connect(out);
  if (cat === "navigation") {
    try {
      navVoice?.stop();
    } catch {
      /* ya terminó */
    }
    navVoice = src;
  }
  src.start();
}

/** Prueba de sonidos desde Ajustes: ignora el interruptor de la categoría, no el volumen. */
export function preview(name: SoundName) {
  const c = context();
  if (!c || !out) return;
  void preloadSounds().then(() => {
    const key = name === "move" ? "move-1" : name;
    const buf = buffers.get(key);
    if (!buf) return;
    if (c.state === "suspended") void c.resume();
    const s = getPrefs().sound;
    const src = c.createBufferSource();
    src.buffer = buf;
    const g = c.createGain();
    g.gain.value = s.master * (CATEGORY[name] === "navigation" || CATEGORY[name] === "actions" ? s.ui : 1);
    src.connect(g).connect(out!);
    src.start();
  });
}
