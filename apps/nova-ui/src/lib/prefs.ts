// Preferencias de la interfaz (apariencia, movimiento, sonido). Viven en este equipo
// (localStorage del WebView de NOVA, compartido por la ventana principal y el Switcher) y se
// aplican al instante: atributos en <html> y un evento para quien escuche.

import { useSyncExternalStore } from "react";

/** «nova» es el verde aurora de NOVA (antes rosa, que ahora es «rose»). */
export type Accent = "nova" | "rose" | "starlight" | "oiii" | "sodium";
export type Motion = "full" | "reduced" | "off";
export type Density = "comfortable" | "compact";

export interface SoundPrefs {
  /** Interruptor general de sonidos de interfaz. */
  enabled: boolean;
  navigation: boolean;
  actions: boolean;
  quickResume: boolean;
  startup: boolean;
  /** 0–1. */
  master: number;
  /** 0–1 (multiplica a master para navegación y acciones). */
  ui: number;
}

export interface Prefs {
  accent: Accent;
  motion: Motion;
  /** El fondo sigue al juego enfocado (arte del juego). */
  dynamicBackground: boolean;
  density: Density;
  sound: SoundPrefs;
  /** Vibración breve del mando al entrar a un juego (opcional; desactivada por defecto). */
  haptics: boolean;
  /** Módulos de Inicio visibles (Ajustes → Apariencia). El orden lo fija HOME_MODULES. */
  home: Record<HomeModule, boolean>;
}

/** Módulos de Inicio, en orden. Fijados y accesos personalizados llegarán cuando el agente los guarde. */
export type HomeModule = "quick-resume" | "jump-back-in" | "favorites" | "shortcuts";
export const HOME_MODULES: { id: HomeModule; label: string }[] = [
  { id: "jump-back-in", label: "Seguir jugando" },
  { id: "quick-resume", label: "Quick Resume" },
  { id: "favorites", label: "Favoritos" },
  { id: "shortcuts", label: "Tu equipo" },
];

export const DEFAULT_PREFS: Prefs = {
  accent: "nova",
  motion: "full",
  dynamicBackground: true,
  density: "comfortable",
  haptics: false,
  home: { "quick-resume": true, "jump-back-in": true, favorites: true, shortcuts: true },
  sound: { enabled: true, navigation: true, actions: true, quickResume: true, startup: true, master: 0.7, ui: 0.8 },
};

const KEY = "nova.prefs.v1";
const listeners = new Set<() => void>();

function read(): Prefs {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return DEFAULT_PREFS;
    const p = JSON.parse(raw) as Partial<Prefs>;
    return { ...DEFAULT_PREFS, ...p, sound: { ...DEFAULT_PREFS.sound, ...(p.sound ?? {}) }, home: { ...DEFAULT_PREFS.home, ...(p.home ?? {}) } };
  } catch {
    return DEFAULT_PREFS;
  }
}

let current: Prefs = read();

export function getPrefs(): Prefs {
  return current;
}

/** Aplica las preferencias visuales al documento (atributos que lee el CSS). */
export function applyPrefs(p: Prefs = current) {
  const root = document.documentElement;
  root.dataset.accent = p.accent;
  root.dataset.motion = p.motion;
  root.dataset.density = p.density;
  root.dataset.dynamicBg = p.dynamicBackground ? "on" : "off";
}

export function setPrefs(patch: Partial<Prefs> | ((p: Prefs) => Prefs)) {
  current = typeof patch === "function" ? patch(current) : { ...current, ...patch };
  try {
    localStorage.setItem(KEY, JSON.stringify(current));
  } catch {
    /* sin almacenamiento: dura esta sesión */
  }
  applyPrefs(current);
  listeners.forEach((l) => l());
}

export function setSoundPrefs(patch: Partial<SoundPrefs>) {
  setPrefs((p) => ({ ...p, sound: { ...p.sound, ...patch } }));
}

// Otra ventana (Switcher ↔ principal) cambió las preferencias.
if (typeof window !== "undefined") {
  window.addEventListener("storage", (e) => {
    if (e.key !== KEY) return;
    current = read();
    applyPrefs(current);
    listeners.forEach((l) => l());
  });
}

export function usePrefs(): Prefs {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => current,
  );
}

/** ¿Se debe animar? Respeta la preferencia del sistema y la de NOVA. */
export function motionAllowed(): boolean {
  return current.motion === "full" && !matchMedia("(prefers-reduced-motion: reduce)").matches;
}
