import type { ButtonHTMLAttributes, ReactNode } from "react";

import { focusable, type FocusableOpts } from "../../nav";

export type ButtonVariant = "star" | "glass" | "quiet" | "danger";
export type ButtonSize = "sm" | "md" | "lg" | "xl";

/**
 * Botón de NOVA. `star` es la acción principal de la pantalla (una sola: la regla de la
 * estrella), `glass` las secundarias, `quiet` las terciarias y `danger` las destructivas.
 * Sin `children`, es un botón de icono: `label` es obligatorio y el anillo lo muestra.
 */
export function Button({
  variant = "glass",
  size = "md",
  icon,
  label,
  focusKey,
  autoFocus,
  busy,
  nav,
  className = "",
  children,
  ...rest
}: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "autoFocus"> & {
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: ReactNode;
  /** Nombre accesible (obligatorio en botones de icono). */
  label?: string;
  focusKey?: string;
  autoFocus?: boolean;
  /** Operación en curso: el botón se atenúa y anuncia que está ocupado. */
  busy?: boolean;
  nav?: FocusableOpts;
}) {
  const iconOnly = !children;
  return (
    <button
      type="button"
      className={`btn btn--${variant} btn--${size}${iconOnly ? " btn--icon" : ""} ${className}`}
      aria-label={label}
      aria-busy={busy || undefined}
      {...focusable("button", focusKey, { autoFocus, tip: iconOnly ? label : undefined, ...nav })}
      {...rest}
    >
      {icon}
      {children && <span className="btn__label">{children}</span>}
    </button>
  );
}
