// API de navegación para las vistas. Toda pieza interactiva de NOVA se declara con estas tres
// piezas; nada escribe `data-nav` ni estilos de foco a mano (lo comprueba la prueba e2e).
//
//   <button {...focusable("button", "hero:play")}>…</button>   elemento navegable con su tipo
//   <NavZone id="row-qr" axis="x">…</NavZone>                    fila, lista o cuadrícula
//   <FocusScope onCancel={close} label="Opciones">…</FocusScope>  modal, menú o selector

import { createElement, useEffect, useLayoutEffect, useRef, type HTMLAttributes, type ReactNode } from "react";

import { pushScope, type Axis } from "./engine";

/**
 * Tipos de elemento navegable. Cada tipo tiene un único tratamiento de foco en `styles/focus.css`
 * (forma del anillo, elevación, escala) y un único sonido.
 *
 * - `card`: portada o tarjeta de juego (el anillo rodea el arte, con el destello de NOVA).
 * - `button`: botón con texto o icono.
 * - `tab`: pestaña de sección.
 * - `item`: entrada de una lista (categorías, índice de Ajustes, opciones de un menú).
 * - `control`: interruptor, deslizante u opción de un control segmentado.
 * - `field`: campo de texto (el anillo rodea el campo entero).
 */
export type NavKind = "card" | "button" | "tab" | "item" | "control" | "field";

export interface FocusableOpts {
  /** Recibe el foco al entrar en la pantalla o en el ámbito. */
  autoFocus?: boolean;
  /** Izquierda/derecha ajustan el control (evento `nova-adjust`) en lugar de mover el foco. */
  adjust?: boolean;
  /** Tiene opciones (X, clic derecho): evento `nova-options`. */
  options?: boolean;
  /** Selector CSS de un hijo al que se ajusta el anillo (el arte de una portada), o «^selector» para un ancestro. */
  ring?: string;
  /** Nombre que el anillo muestra como información (botones de solo icono). */
  tip?: string;
}

export function focusable(kind: NavKind, key?: string, opts: FocusableOpts = {}) {
  return {
    "data-nav": "",
    "data-nav-kind": kind,
    "data-focus-key": key,
    "data-autofocus": opts.autoFocus ? "" : undefined,
    "data-nav-adjust": opts.adjust ? "" : undefined,
    "data-nav-options": opts.options ? "" : undefined,
    "data-nav-ring": opts.ring,
    "data-nav-tip": opts.tip,
  } as const;
}

type ZoneProps = HTMLAttributes<HTMLElement> & {
  id: string;
  /** `x`: fila o carrusel · `y`: lista vertical · `grid`: cuadrícula (por defecto). */
  axis?: Axis;
  as?: "div" | "section" | "nav" | "aside" | "header" | "ul" | "footer";
  children?: ReactNode;
};

/** Zona de navegación: agrupa elementos que se recorren juntos y recuerda su selección. */
export function NavZone({ id, axis = "grid", as = "div", children, ...rest }: ZoneProps) {
  return createElement(as, { ...rest, "data-nav-zone": id, "data-nav-axis": axis }, children);
}

/**
 * Ámbito de foco (modal, menú contextual, selector). Mientras está montado el foco no sale de él;
 * B / Escape llaman a `onCancel`; al desmontarse el foco vuelve a quien lo abrió.
 */
export function FocusScope({
  onCancel,
  label,
  role = "dialog",
  className,
  children,
  style,
  modal = true,
}: {
  onCancel: () => void;
  label: string;
  role?: "dialog" | "alertdialog" | "menu" | "listbox";
  className?: string;
  children: ReactNode;
  style?: React.CSSProperties;
  modal?: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const cancel = useRef(onCancel);
  cancel.current = onCancel;
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    return pushScope(el);
  }, []);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const onCancelEv = () => cancel.current();
    el.addEventListener("nova-cancel", onCancelEv);
    return () => el.removeEventListener("nova-cancel", onCancelEv);
  }, []);
  return (
    <div ref={ref} className={className} style={style} role={role} aria-modal={modal || undefined} aria-label={label} data-nav-modal="">
      {children}
    </div>
  );
}
