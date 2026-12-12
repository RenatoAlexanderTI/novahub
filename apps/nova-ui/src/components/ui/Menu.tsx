import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Check } from "lucide-react";
import { createPortal } from "react-dom";

import { FocusScope, NavZone, focusable } from "../../nav";
import { play } from "../../lib/sound";

export interface MenuItem {
  id: string;
  label: string;
  icon?: ReactNode;
  /** Opción marcada (selectores). */
  checked?: boolean;
  danger?: boolean;
  disabled?: boolean;
  hint?: string;
  run: () => void;
}

/**
 * Menú flotante: menú contextual de una portada (X o clic derecho) y lista de un selector. Es un
 * ámbito de foco: el foco no sale, B lo cierra y vuelve al elemento que lo abrió. Se coloca junto
 * a su ancla sin salirse de la pantalla.
 */
export function Menu({
  anchor,
  title,
  items,
  onClose,
  role = "menu",
}: {
  anchor: { x: number; y: number; rect?: DOMRect };
  title: string;
  items: MenuItem[];
  onClose: () => void;
  role?: "menu" | "listbox";
}) {
  const panel = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  useLayoutEffect(() => {
    play("menu-open");
    const el = panel.current!;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    const m = 16;
    const r = anchor.rect;
    // Debajo del ancla si cabe; si no, encima; horizontalmente alineado y dentro de la pantalla.
    let top = r ? r.bottom + 8 : anchor.y;
    if (top + h > innerHeight - m) top = r ? r.top - h - 8 : anchor.y - h;
    let left = r ? r.left : anchor.x;
    left = Math.min(Math.max(m, left), innerWidth - w - m);
    setPos({ left, top: Math.min(Math.max(m, top), innerHeight - h - m) });
  }, [anchor]);
  const close = () => {
    play("menu-close");
    onClose();
  };
  const checkedId = items.find((i) => i.checked)?.id;
  return createPortal(
    <div className="menu-layer" onPointerDown={(e) => e.target === e.currentTarget && close()} onContextMenu={(e) => e.preventDefault()}>
      <FocusScope onCancel={close} label={title} role={role} className="menu" style={pos ? { left: pos.left, top: pos.top } : { visibility: "hidden" }}>
        <div ref={panel}>
          <p className="menu__title">{title}</p>
          <NavZone id="menu" axis="y" className="menu__list">
            {items.map((it) => (
              <button
                type="button"
                key={it.id}
                className={`menu__item${it.danger ? " menu__item--danger" : ""}`}
                role={role === "listbox" ? "option" : "menuitem"}
                aria-selected={role === "listbox" ? !!it.checked : undefined}
                disabled={it.disabled}
                onClick={() => {
                  play("select");
                  onClose();
                  it.run();
                }}
                {...focusable("item", `menu:${it.id}`, { autoFocus: checkedId ? it.id === checkedId : it === items[0] })}
              >
                <span className="menu__icon" aria-hidden>
                  {it.icon ?? (it.checked ? <Check size={17} /> : null)}
                </span>
                <span className="menu__label">{it.label}</span>
                {it.hint && <span className="menu__hint">{it.hint}</span>}
              </button>
            ))}
          </NavZone>
        </div>
      </FocusScope>
    </div>,
    document.body,
  );
}
