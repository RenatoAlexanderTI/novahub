// NOVA Focus Engine — el único sistema de navegación de NOVA (ventana principal y Switcher).
//
// Teclado, mando (pulsaciones nativas de XInput que llegan como `nova://pad`) y ratón pasan por
// aquí. Ningún componente decide por su cuenta adónde va el foco ni cómo se dibuja: las vistas
// declaran su estructura con la API de `nav/react.tsx` (`focusable()`, `<NavZone>`,
// `<FocusScope>`) y el motor resuelve:
//
// - **Jerarquía.** Pantalla (`main`) → ámbito (el documento, o el modal/menú/selector superior)
//   → zona (`data-nav-zone`, con eje: fila `x`, lista `y` o cuadrícula `grid`) → elemento
//   (`data-nav`, con tipo `data-nav-kind`). Un único foco activo por ámbito.
// - **Navegación espacial.** Dentro de una zona, por geometría real; el eje de la zona fija qué
//   direcciones se quedan dentro (una fila no atrapa arriba/abajo, una lista no atrapa
//   izquierda/derecha). Al salir, se entra en la zona vecina por su último elemento enfocado.
// - **Ámbitos.** Pila de modales, menús contextuales y selectores: el foco no sale del superior
//   y, al cerrarse, vuelve a quien lo abrió (`pushScope`).
// - **Visibilidad.** Nunca se elige un elemento oculto, recortado por su contenedor o fuera de la
//   pantalla; el elemento enfocado se desplaza a la vista entero y con margen.
// - **Recuperación.** Si el elemento enfocado desaparece, el foco pasa al más cercano de su zona.
// - **Controles.** Los elementos `data-nav-adjust` (deslizantes) reciben izquierda/derecha como
//   ajuste (`nova-adjust`); los campos de texto conservan el cursor; X abre las opciones del
//   elemento (`data-nav-options` → `nova-options`).
// - **Modalidad.** `data-input` = `pad` | `keys` | `mouse` en <html>. Solo un clic cambia a
//   `mouse`: mover el ratón no quita ni oculta el foco.

import { motionAllowed } from "../lib/prefs";
import { play } from "../lib/sound";

export type Dir = "l" | "r" | "u" | "d";
export type InputMode = "pad" | "keys" | "mouse";
export type Axis = "x" | "y" | "grid";

const MARGIN = 28; // margen al desplazar: el anillo de foco nunca queda cortado por un borde

const root = () => document.documentElement;

export function inputMode(): InputMode {
  return (root().dataset.input as InputMode) ?? "keys";
}

export function setInputMode(m: InputMode) {
  if (root().dataset.input !== m) root().dataset.input = m;
}

// ---------------------------------------------------------------- ámbitos

/** Ámbito activo: el modal superior abierto, o el documento. */
export function navScope(): ParentNode {
  const modals = Array.from(document.querySelectorAll<HTMLElement>("[data-nav-modal], dialog[open]")).filter((m) => m.isConnected && rendered(m));
  return modals[modals.length - 1] ?? document;
}

/**
 * Abre un ámbito (modal, menú, selector): el foco entra en él y, al cerrarlo con la función
 * devuelta, vuelve al elemento que lo abrió (o al más cercano si ya no existe).
 */
export function pushScope(scope: HTMLElement, opener: HTMLElement | null = document.activeElement as HTMLElement | null): () => void {
  const from = opener && opener !== document.body ? opener : null;
  const fromKey = from?.closest("[data-focus-key]")?.getAttribute("data-focus-key") ?? null;
  requestAnimationFrame(() => {
    if (!scope.contains(document.activeElement)) focusFirst(scope);
  });
  return () => {
    // Solo se devuelve el foco si sigue dentro del ámbito que se cierra (o se perdió). Se hace en
    // el acto (antes de que el ámbito salga del DOM), así la recuperación automática no compite.
    const a = document.activeElement;
    if (a && a !== document.body && !scope.contains(a)) return;
    if (from?.isConnected && !from.hasAttribute("disabled")) {
      from.focus({ preventScroll: true });
      reveal(from);
      return;
    }
    requestAnimationFrame(() => {
      const byKey = fromKey ? navigable().find((el) => el.closest("[data-focus-key]")?.getAttribute("data-focus-key") === fromKey) : null;
      if (byKey) focusEl(byKey, { sound: false });
      else recover() || focusFirst();
    });
  };
}

// ---------------------------------------------------------------- visibilidad

function rendered(el: HTMLElement): boolean {
  if (el.closest("[inert], [aria-hidden='true']")) return false;
  const r = el.getBoundingClientRect();
  if (r.width === 0 && r.height === 0) return false;
  const cs = getComputedStyle(el);
  return cs.visibility !== "hidden" && cs.display !== "none";
}

/**
 * Visible de verdad: renderizado y no recortado por completo por un contenedor
 * que no se puede desplazar (un panel plegado). Lo que está fuera de la pantalla pero dentro de un
 * contenedor con desplazamiento sí es navegable: el motor lo trae a la vista.
 */
function visible(el: HTMLElement): boolean {
  if (!rendered(el)) return false;
  const r = el.getBoundingClientRect();
  for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) {
    // (La opacidad no cuenta: una animación de entrada no saca a un elemento de la navegación.)
    const cs = getComputedStyle(p);
    const clip = cs.overflowX + cs.overflowY;
    if (/hidden|clip/.test(clip) && !/(auto|scroll)/.test(clip)) {
      const c = p.getBoundingClientRect();
      if (r.right <= c.left || r.left >= c.right || r.bottom <= c.top || r.top >= c.bottom) return false;
    }
  }
  return true;
}

export function navigable(scope: ParentNode = navScope()): HTMLElement[] {
  return Array.from(scope.querySelectorAll<HTMLElement>("[data-nav]")).filter(
    (el) => !el.hasAttribute("disabled") && el.getAttribute("aria-disabled") !== "true" && visible(el),
  );
}

/** Región (barra superior, contenido…): los movimientos horizontales nunca cambian de región. */
function regionOf(el: Element): string {
  return el.closest<HTMLElement>("[data-nav-region]")?.dataset.navRegion ?? "main";
}

function zoneOf(el: Element): HTMLElement | null {
  return el.closest<HTMLElement>("[data-nav-zone]");
}

function axisOf(zone: HTMLElement | null): Axis {
  return (zone?.dataset.navAxis as Axis) ?? "grid";
}

// ---------------------------------------------------------------- memoria por zona

/** Último elemento enfocado de cada zona: una fila se recupera por donde se dejó. */
const zoneMemory = new WeakMap<Element, HTMLElement>();
let last: { el: HTMLElement; rect: DOMRect; zone: Element | null; key: string | null } | null = null;

function remember(el: HTMLElement) {
  const zone = zoneOf(el);
  if (zone) zoneMemory.set(zone, el);
  last = { el, rect: el.getBoundingClientRect(), zone, key: el.closest("[data-focus-key]")?.getAttribute("data-focus-key") ?? null };
}

/** Elemento seleccionado de una zona (el último enfocado), para pintar la selección persistente. */
export function zoneSelection(zone: Element): HTMLElement | null {
  const el = zoneMemory.get(zone);
  return el?.isConnected ? el : null;
}

// ---------------------------------------------------------------- geometría

function center(r: DOMRect) {
  return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
}

/**
 * Puntuación de un candidato en una dirección (menor = mejor): distancia entre bordes en el eje
 * del movimiento + desplazamiento en el eje cruzado (nulo si se solapan: misma fila o columna).
 */
export function score(a: DOMRect, b: DOMRect, dir: Dir): number | null {
  const horiz = dir === "l" || dir === "r";
  const gap = dir === "r" ? b.left - a.right : dir === "l" ? a.left - b.right : dir === "d" ? b.top - a.bottom : a.top - b.bottom;
  if (gap < -Math.min(horiz ? a.width : a.height, horiz ? b.width : b.height) * 0.5) return null;
  const overlap = horiz ? Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) : Math.min(a.right, b.right) - Math.max(a.left, b.left);
  const ca = center(a);
  const cb = center(b);
  const cross = overlap > 0 ? 0 : horiz ? Math.abs(cb.y - ca.y) : Math.abs(cb.x - ca.x);
  const align = horiz ? 0 : Math.abs(cb.x - ca.x) * 0.15;
  return Math.max(gap, 0) + cross * 3 + align;
}

const ROW_BAND = 36; // px: elementos cuya distancia vertical difiere menos que esto están en la misma fila

function best(from: DOMRect, cands: HTMLElement[], dir: Dir): HTMLElement | null {
  const vertical = dir === "u" || dir === "d";
  const scored: { el: HTMLElement; s: number; gap: number; cross: number }[] = [];
  for (const el of cands) {
    const r = el.getBoundingClientRect();
    const s = score(from, r, dir);
    if (s === null) continue;
    const gap = Math.max(0, dir === "d" ? r.top - from.bottom : from.top - r.bottom);
    const cross = Math.abs(center(r).x - center(from).x);
    scored.push({ el, s, gap, cross });
  }
  if (!scored.length) return null;
  if (vertical) {
    // Arriba/abajo: siempre la fila inmediata (la banda más cercana); dentro de ella, la más
    // alineada. Así nunca se salta una fila por estar desplazada a un lado.
    const near = Math.min(...scored.map((c) => c.gap));
    const band = scored.filter((c) => c.gap <= near + ROW_BAND);
    band.sort((a, b) => a.cross - b.cross || a.gap - b.gap);
    return band[0].el;
  }
  scored.sort((a, b) => a.s - b.s);
  return scored[0].el;
}

/** ¿El eje de la zona retiene esta dirección? Una fila retiene ←→; una lista, ↑↓; una cuadrícula, todas. */
function zoneKeeps(axis: Axis, dir: Dir) {
  if (axis === "x") return dir === "l" || dir === "r";
  if (axis === "y") return dir === "u" || dir === "d";
  return true;
}

/**
 * Siguiente elemento en una dirección. Primero dentro de la zona activa, incluidas sus zonas
 * anidadas (un segmentado dentro del panel de Ajustes), si el eje de la zona retiene esa
 * dirección; si no, fuera de ella, prefiriendo la misma región.
 */
export function findNext(active: HTMLElement, dir: Dir, items: HTMLElement[] = navigable()): HTMLElement | null {
  const a = active.getBoundingClientRect();
  const zone = zoneOf(active);
  const horizontal = dir === "l" || dir === "r";
  const region = regionOf(active);
  const others = items.filter((el) => el !== active && (!horizontal || regionOf(el) === region));
  let pick: HTMLElement | null = null;
  if (zone && zoneKeeps(axisOf(zone), dir))
    pick = best(
      a,
      others.filter((el) => zone.contains(el)),
      dir,
    );
  // Al salir de una zona anidada (un segmentado en una fila de Ajustes) se busca primero en la
  // zona que la contiene, si su eje retiene esa dirección: la fila siguiente del mismo panel.
  for (let anc = zone?.parentElement?.closest<HTMLElement>("[data-nav-zone]") ?? null; !pick && anc; anc = anc.parentElement?.closest<HTMLElement>("[data-nav-zone]") ?? null) {
    if (zoneKeeps(axisOf(anc), dir))
      pick = best(
        a,
        others.filter((el) => anc!.contains(el) && !zone!.contains(el)),
        dir,
      );
  }
  if (!pick) {
    const outside = others.filter((el) => !zone || !zone.contains(el));
    pick = best(
      a,
      outside.filter((el) => regionOf(el) === region),
      dir,
    ) ?? best(a, outside, dir);
  }
  if (!pick) return null;
  // Al entrar en otra zona se vuelve a su último elemento enfocado (si sigue ahí y está en esa
  // dirección): una fila de portadas o un segmentado conservan su posición.
  const z = zoneOf(pick);
  if (z && z !== zone) {
    // Sin recuerdo, una barra de secciones se entra por la sección actual, no por la más cercana.
    const mem = zoneMemory.get(z) ?? z.querySelector<HTMLElement>('[data-nav][aria-current="page"]');
    if (mem && mem !== pick && mem.isConnected && items.includes(mem) && score(a, mem.getBoundingClientRect(), dir) !== null) return mem;
  }
  return pick;
}

// ---------------------------------------------------------------- desplazamiento

export function scrollParents(el: HTMLElement): HTMLElement[] {
  const out: HTMLElement[] = [];
  let p = el.parentElement;
  while (p && p !== document.body) {
    const cs = getComputedStyle(p);
    if (/(auto|scroll)/.test(cs.overflowX + cs.overflowY) && (p.scrollHeight > p.clientHeight || p.scrollWidth > p.clientWidth)) out.push(p);
    p = p.parentElement;
  }
  return out;
}

/** Deja el elemento entero a la vista dentro de cada contenedor con desplazamiento, con margen. */
export function reveal(el: HTMLElement, smooth = motionAllowed()) {
  for (const sc of scrollParents(el)) {
    const box = sc.getBoundingClientRect();
    // `scroll-padding` del contenedor = lo que tapan barras fijas (cabeceras, barra contextual).
    const cs = getComputedStyle(sc);
    const pad = (v: string) => (v === "auto" ? 0 : parseFloat(v) || 0);
    const c = { top: box.top + pad(cs.scrollPaddingTop), bottom: box.bottom - pad(cs.scrollPaddingBottom), left: box.left + pad(cs.scrollPaddingLeft), right: box.right - pad(cs.scrollPaddingRight), height: 0 };
    c.height = c.bottom - c.top;
    // Filas (eje x): se intenta mostrar la fila entera con su título (la sección que la contiene).
    // Cuadrículas y listas: solo el elemento (mostrar toda la cuadrícula escondería la cabecera).
    const zone = zoneOf(el);
    const row = zone && axisOf(zone) === "x" ? (zone.closest("section") as HTMLElement | null) ?? zone : null;
    const zr = row && sc.contains(row) ? row.getBoundingClientRect() : null;
    const r = el.getBoundingClientRect();
    const vr = zr && zr.height <= c.height - MARGIN * 2 ? zr : r;
    let dy = 0;
    if (vr.top < c.top + MARGIN) dy = vr.top - c.top - MARGIN;
    else if (vr.bottom > c.bottom - MARGIN) dy = vr.bottom - c.bottom + MARGIN;
    if (vr !== r) {
      if (r.top - dy < c.top + MARGIN) dy = r.top - c.top - MARGIN;
      else if (r.bottom - dy > c.bottom - MARGIN) dy = r.bottom - c.bottom + MARGIN;
    }
    // Cerca del principio del contenido se vuelve arriba del todo: las cabeceras reaparecen.
    const contentTop = vr.top - box.top + sc.scrollTop;
    if (dy < 0 && contentTop < (box.bottom - box.top) * 0.42) dy = -sc.scrollTop;
    let dx = 0;
    if (r.left < c.left + MARGIN) dx = r.left - c.left - MARGIN;
    else if (r.right > c.right - MARGIN) dx = r.right - c.right + MARGIN;
    if (sc.scrollHeight <= sc.clientHeight) dy = 0;
    if (sc.scrollWidth <= sc.clientWidth) dx = 0;
    if (dx || dy) sc.scrollBy({ left: dx, top: dy, behavior: smooth ? "smooth" : "auto" });
  }
}

export function focusEl(el: HTMLElement, opts: { sound?: boolean; from?: HTMLElement | null } = {}) {
  if (opts.sound !== false && opts.from) {
    const card = (e: HTMLElement) => e.dataset.navKind === "card";
    play(card(el) && card(opts.from) ? "card" : "move");
  }
  el.focus({ preventScroll: true });
  reveal(el);
}

/** Primer elemento sensato de un ámbito: `data-autofocus`, si no el primero navegable. */
export function focusFirst(scope: ParentNode = navScope()): boolean {
  const items = navigable(scope);
  const el = scope.querySelector<HTMLElement>("[data-autofocus]:not([disabled])") ?? items[0];
  if (el && (items.includes(el) || el.matches("[data-autofocus]"))) {
    focusEl(el, { sound: false });
    return true;
  }
  return false;
}

// ---------------------------------------------------------------- acciones

/** ¿El cursor de un campo de texto está en el borde hacia el que se pulsa? Entonces se sale del campo. */
function caretAtEdge(el: HTMLInputElement | HTMLTextAreaElement, dir: Dir): boolean {
  try {
    const v = el.value ?? "";
    if (el.selectionStart !== el.selectionEnd) return false;
    return dir === "l" ? el.selectionStart === 0 : el.selectionEnd === v.length;
  } catch {
    return true; // tipos sin cursor (search en algunos motores): siempre se puede salir
  }
}

export function isText(el: Element | null): el is HTMLInputElement | HTMLTextAreaElement {
  return !!el && (el.matches("textarea, [contenteditable]") || (el.matches("input") && !["range", "checkbox", "radio", "button", "submit"].includes((el as HTMLInputElement).type)));
}

/** Ajuste de un control (deslizante): el propio control decide el paso y emite su sonido. */
function adjust(el: HTMLElement, sign: 1 | -1) {
  if (el.matches("input[type=range]")) {
    const inp = el as HTMLInputElement;
    const step = Number(inp.step) || 1;
    const v = Math.min(Number(inp.max || 100), Math.max(Number(inp.min || 0), Number(inp.value) + sign * step));
    if (String(v) === inp.value) return;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(inp, String(v));
    inp.dispatchEvent(new Event("input", { bubbles: true }));
    inp.dispatchEvent(new Event("change", { bubbles: true }));
    play("move");
    return;
  }
  el.dispatchEvent(new CustomEvent("nova-adjust", { detail: sign }));
}

/** Mueve el foco en una dirección. Devuelve si la pulsación se consumió. */
export function move(dir: Dir): boolean {
  const scope = navScope();
  const items = navigable(scope);
  if (!items.length) return false;
  const active = document.activeElement as HTMLElement | null;
  if (active && (active.hasAttribute("data-nav-adjust") || active.matches("input[type=range]")) && (dir === "l" || dir === "r")) {
    adjust(active, dir === "r" ? 1 : -1);
    return true;
  }
  if (isText(active) && (dir === "l" || dir === "r") && !caretAtEdge(active, dir)) return false; // mueve el cursor del texto
  if (!active || active === document.body || !items.includes(active)) {
    // Sin foco (o fuera del ámbito): el último elemento, el más cercano a él o el primero.
    if (last && last.el.isConnected && items.includes(last.el)) focusEl(last.el, { sound: false });
    else if (!recover()) focusFirst(scope);
    return true;
  }
  const next = findNext(active, dir, items);
  if (next) {
    focusEl(next, { from: active });
    return true;
  }
  return false;
}

/** El elemento enfocado desapareció: el más cercano a donde estaba, preferiblemente en su zona. */
export function recover(): boolean {
  const items = navigable();
  if (!items.length || !last) return false;
  const byKey = last.key ? items.find((el) => el.closest("[data-focus-key]")?.getAttribute("data-focus-key") === last!.key) : null;
  if (byKey) {
    focusEl(byKey, { sound: false });
    return true;
  }
  const c = center(last.rect);
  const sameZone = last.zone?.isConnected ? items.filter((el) => zoneOf(el) === last!.zone) : [];
  const pool = sameZone.length ? sameZone : items;
  let pick: HTMLElement | null = null;
  let min = Infinity;
  for (const el of pool) {
    const p = center(el.getBoundingClientRect());
    const d = Math.hypot(p.x - c.x, p.y - c.y);
    if (d < min) {
      min = d;
      pick = el;
    }
  }
  if (pick) focusEl(pick, { sound: false });
  return !!pick;
}

/** Pulsación «A»: activa el elemento enfocado con estado de pulsado (lo ve también el anillo). */
export function activate(): void {
  const el = document.activeElement as HTMLElement | null;
  if (!el || el === document.body) {
    move("d");
    return;
  }
  if (isText(el)) return; // ya se puede escribir
  el.classList.add("is-pressed");
  window.dispatchEvent(new CustomEvent("nova-press"));
  window.setTimeout(() => el.classList.remove("is-pressed"), 140);
  el.click();
}

/** Pulsación «B»: cierra el ámbito superior si lo hay; si no, devuelve `false` (volver atrás). */
export function cancelModal(): boolean {
  const scope = navScope();
  if (scope === document) return false;
  (scope as HTMLElement).dispatchEvent(new Event("nova-cancel"));
  return true;
}

/**
 * Pulsación «X» (o la tecla Menú contextual / Mayús+F10): abre las opciones del elemento enfocado
 * si las tiene. Devuelve si alguien las abrió.
 */
export function openOptions(): boolean {
  const el = document.activeElement as HTMLElement | null;
  const host = el?.closest<HTMLElement>("[data-nav-options]");
  if (!host) return false;
  const r = host.getBoundingClientRect();
  const ev = new CustomEvent("nova-options", { bubbles: true, cancelable: true, detail: { x: r.left + r.width / 2, y: r.top + r.height / 2, anchor: host } });
  host.dispatchEvent(ev);
  return ev.defaultPrevented;
}

/** LT/RT: una pantalla arriba o abajo, y el foco acompaña al contenido visible. */
export function page(container: HTMLElement | null, sign: number) {
  if (!container) return;
  const before = container.scrollTop;
  container.scrollBy({ top: sign * container.clientHeight * 0.8, behavior: "auto" });
  if (container.scrollTop === before) return;
  const c = container.getBoundingClientRect();
  const active = document.activeElement as HTMLElement | null;
  const ax = active && active !== document.body ? center(active.getBoundingClientRect()).x : c.left + c.width / 2;
  const inView = navigable().filter((el) => {
    const r = el.getBoundingClientRect();
    return container.contains(el) && r.top >= c.top + MARGIN / 2 && r.bottom <= c.bottom - MARGIN / 2;
  });
  inView.sort((a, b) => {
    const ra = a.getBoundingClientRect();
    const rb = b.getBoundingClientRect();
    return sign > 0 ? ra.top - rb.top || Math.abs(center(ra).x - ax) - Math.abs(center(rb).x - ax) : rb.bottom - ra.bottom || Math.abs(center(ra).x - ax) - Math.abs(center(rb).x - ax);
  });
  if (inView[0]) focusEl(inView[0], { from: active });
}

// ---------------------------------------------------------------- instalación

let installed = false;

/** Instala el motor (una vez por ventana). */
export function installNav() {
  if (installed) return;
  installed = true;
  if (!root().dataset.input) setInputMode("keys");

  window.addEventListener(
    "keydown",
    (e) => {
      // Solo el teclado real cambia la modalidad (el mando ya fijó `pad`).
      if (e.isTrusted) setInputMode("keys");
    },
    true,
  );
  window.addEventListener("pointerdown", () => setInputMode("mouse"), true);

  window.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.altKey || e.metaKey) return;
    const active = document.activeElement;

    // Tab: recorre solo el ámbito activo (un modal nunca deja escapar el foco).
    if (e.key === "Tab" && !e.ctrlKey) {
      const scope = navScope();
      const items = navigable(scope);
      if (!items.length) return;
      e.preventDefault();
      const i = items.indexOf(active as HTMLElement);
      const next = items[(i + (e.shiftKey ? -1 : 1) + items.length) % items.length];
      focusEl(next, { from: active as HTMLElement });
      return;
    }
    if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
      if (openOptions()) e.preventDefault();
      return;
    }

    const dir = ({ ArrowLeft: "l", ArrowRight: "r", ArrowUp: "u", ArrowDown: "d" } as const)[e.key as "ArrowLeft"];
    if (!dir || e.ctrlKey) return;
    if (active?.closest("select")) return;
    if (isText(active) && (dir === "l" || dir === "r") && !caretAtEdge(active, dir)) return;
    if (active?.matches("textarea")) return;
    if (move(dir)) e.preventDefault();
  });

  document.addEventListener("focusin", (e) => {
    const el = e.target as HTMLElement;
    if (el?.matches?.("[data-nav]")) remember(el);
  });

  // Recuperación: si el elemento enfocado se desmonta, el foco va al más cercano.
  const obs = new MutationObserver(() => {
    if (!last || last.el.isConnected) return;
    const a = document.activeElement;
    if (a && a !== document.body && a.isConnected) return;
    if (inputMode() === "mouse") return; // con ratón el foco no se mueve solo
    requestAnimationFrame(() => {
      const now = document.activeElement;
      if (now && now !== document.body) return;
      recover();
    });
  });
  obs.observe(document.body, { childList: true, subtree: true });

  // Pruebas en el navegador (desarrollo): manejar el motor sin hardware.
  if (!("__TAURI_INTERNALS__" in window)) {
    (window as unknown as { __novaNav: unknown }).__novaNav = { move, activate, recover, focusFirst, navigable, openOptions, cancelModal };
  }
}
