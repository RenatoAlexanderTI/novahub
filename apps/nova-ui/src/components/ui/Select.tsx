import { useRef, useState } from "react";
import { ChevronDown } from "lucide-react";

import { focusable } from "../../nav";
import { Menu } from "./Menu";

/**
 * Selector propio: un botón que muestra el valor y abre una lista navegable (Menu). Sustituye al
 * <select> nativo, que el mando no puede abrir y que dibuja un menú del navegador.
 */
export function Select<T extends string>({
  value,
  options,
  onChange,
  label,
  focusKey,
  className = "",
}: {
  value: T;
  options: { v: T; label: string }[];
  onChange: (v: T) => void;
  label: string;
  focusKey?: string;
  className?: string;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState<DOMRect | null>(null);
  const current = options.find((o) => o.v === value)?.label ?? value;
  return (
    <>
      <button
        ref={ref}
        type="button"
        className={`select ${className}`}
        aria-haspopup="listbox"
        aria-expanded={!!open}
        aria-label={`${label}: ${current}`}
        onClick={() => setOpen(ref.current!.getBoundingClientRect())}
        {...focusable("field", focusKey)}
      >
        <span className="select__label">{label}</span>
        <span className="select__value">{current}</span>
        <ChevronDown size={17} className="select__chev" aria-hidden />
      </button>
      {open && (
        <Menu
          role="listbox"
          title={label}
          anchor={{ x: open.left, y: open.bottom, rect: open }}
          onClose={() => setOpen(null)}
          items={options.map((o) => ({ id: o.v, label: o.label, checked: o.v === value, run: () => onChange(o.v) }))}
        />
      )}
    </>
  );
}
