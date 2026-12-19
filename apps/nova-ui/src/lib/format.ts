import type { Game, SourceKind } from "./types";

const GB = 1024 ** 3;

export function bytes(n: number | null | undefined): string {
  if (n == null) return "no disponible";
  if (n >= GB) return `${(n / GB).toFixed(n >= 100 * GB ? 0 : 1)} GB`;
  if (n >= 1024 ** 2) return `${Math.round(n / 1024 ** 2)} MB`;
  return `${Math.round(n / 1024)} KB`;
}

const rtf = new Intl.RelativeTimeFormat("es", { numeric: "auto" });

export function relative(ts: number | null | undefined): string {
  if (!ts) return "Nunca";
  const diff = ts - Date.now() / 1000;
  const abs = Math.abs(diff);
  if (abs < 60) return "Hace un momento";
  if (abs < 3600) return capitalize(rtf.format(Math.round(diff / 60), "minute"));
  if (abs < 86400) return capitalize(rtf.format(Math.round(diff / 3600), "hour"));
  if (abs < 86400 * 30) return capitalize(rtf.format(Math.round(diff / 86400), "day"));
  return new Date(ts * 1000).toLocaleDateString("es", { day: "numeric", month: "short", year: "numeric" });
}

function capitalize(s: string) {
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** Color de identificación por origen (punto de la etiqueta, nunca logos de marca). */
export const SOURCE_META: Record<SourceKind, { label: string; hue: string }> = {
  STEAM: { label: "Steam", hue: "#6FB7E8" },
  EPIC: { label: "Epic Games", hue: "#D9DEE7" },
  XBOX: { label: "Xbox", hue: "#5DC26A" },
  GOG: { label: "GOG", hue: "#B98BEA" },
  BATTLE_NET: { label: "Battle.net", hue: "#4FA8FF" },
  UBISOFT: { label: "Ubisoft", hue: "#5A8DFF" },
  EA: { label: "EA", hue: "#FF6E6E" },
  RIOT: { label: "Riot", hue: "#FF5A4E" },
  ROCKSTAR: { label: "Rockstar", hue: "#F5C842" },
  AMAZON: { label: "Amazon", hue: "#4DC3C7" },
  ITCH: { label: "itch.io", hue: "#FF7A85" },
  CUSTOM: { label: "Personalizado", hue: "#FFB23F" },
};

export const ALL_SOURCES = Object.keys(SOURCE_META) as SourceKind[];

export const INSTALL_LABEL: Record<Game["install_state"], string> = {
  INSTALLED: "Instalado",
  NOT_INSTALLED: "No instalado",
  PATH_MISSING: "Carpeta no encontrada",
  INSTALLING: "Instalando",
  UPDATING: "Actualizando",
  UNAVAILABLE: "No disponible",
  UNKNOWN: "Estado desconocido",
};

/** ¿Se puede jugar ya? (instalado, o actualizándose: el launcher decide si espera). */
export const isPlayable = (g: Pick<Game, "install_state">) => g.install_state === "INSTALLED" || g.install_state === "UPDATING";
/** ¿Está (o se está poniendo) en este PC? Lo demás va a «Mi biblioteca». */
export const onThisPc = (g: Pick<Game, "install_state">) => ["INSTALLED", "UPDATING", "INSTALLING", "PATH_MISSING", "UNKNOWN"].includes(g.install_state);
/** ¿Se puede instalar desde NOVA? (Steam y Epic, no instalado). */
export const installable = (g: Pick<Game, "install_state" | "source">) => g.install_state === "NOT_INSTALLED" && (g.source === "STEAM" || g.source === "EPIC");

/** Texto del estado de instalación, con progreso o petición pendiente. */
export function installText(g: Game): string {
  if (g.install_requested_at && g.install_state === "NOT_INSTALLED") return `Esperando a ${g.source === "EPIC" ? "Epic Games Launcher" : "Steam"}`;
  if ((g.install_state === "INSTALLING" || g.install_state === "UPDATING") && g.progress != null) return `${INSTALL_LABEL[g.install_state]} ${g.progress} %`;
  return INSTALL_LABEL[g.install_state];
}

/** De dónde sale que es tuyo (para la ficha). */
export const OWNERSHIP_LABEL: Record<NonNullable<Game["owned_via"]>, string> = {
  LOCAL_INSTALL: "Instalado en este PC",
  ACCOUNT_API: "En tu cuenta (confirmado por la API de Steam)",
  LAUNCHER_CACHE: "En tu biblioteca según el Epic Games Launcher de este PC",
  FAMILY_API: "En la biblioteca compartida de tu familia de Steam",
};

/** Origen de la licencia, para la ficha y el panel de la Biblioteca. */
export function originText(g: Game): string | null {
  switch (g.origin) {
    case "OWNED":
      return "Tuyo";
    case "FAMILY_SHARED":
      return g.loan_ended_at ? "Steam Families, préstamo no disponible" : "Steam Families, préstamo";
    case "UNKNOWN":
      return "Sin determinar";
    default:
      return null;
  }
}

/** Dueño de un préstamo, abreviado (SteamID64 → «…2327»). */
export function ownerShort(id: string | null | undefined): string | null {
  return id ? `cuenta …${id.slice(-4)}` : null;
}

export function hasArt(g: Game, kind: Game["artwork"][number]["kind"]) {
  return g.artwork.find((a) => a.kind === kind);
}

/** Versión estable del arte de un juego para invalidar caché cuando cambia. */
export function artVersion(g: Game, kind: Game["artwork"][number]["kind"]) {
  const a = hasArt(g, kind);
  if (!a) return "";
  let h = 0;
  for (const c of a.path) h = (h * 31 + c.charCodeAt(0)) | 0;
  return (h >>> 0).toString(36);
}

export function anticheatOf(g: Game): string[] {
  return (g.compat?.reasons ?? []).filter((r) => r.startsWith("ANTICHEAT:")).map((r) => r.slice(10));
}

export function launchSummary(g: Game): string {
  const l = g.launch;
  switch (l.kind) {
    case "URI":
      return l.uri;
    case "SHORTCUT":
      return l.path;
    default:
      return [l.path, ...l.args.map((a) => (a.includes(" ") ? `"${a}"` : a))].join(" ");
  }
}

/** Tono estable a partir del nombre, para portadas tipográficas. */
export function nameHue(name: string): number {
  let h = 0;
  for (const c of name) h = (h * 33 + c.charCodeAt(0)) % 360;
  return h;
}
