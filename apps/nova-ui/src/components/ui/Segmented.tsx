import { NavZone, focusable } from "../../nav";
import { play } from "../../lib/sound";

/**
 * Control segmentado (radiogroup): izquierda/derecha recorren las opciones (zona de eje x) y A
 * elige. La opción elegida se rellena; la enfocada lleva el anillo.
 */
export function Segmented<T extends string | number>({
  value,
  options,
  onChange,
  label,
  id,
}: {
  value: T;
  options: { v: T; label: string }[];
  onChange: (v: T) => void;
  label: string;
  id: string;
}) {
  return (
    <NavZone id={`seg:${id}`} axis="x" className="seg" role="radiogroup" aria-label={label}>
      {options.map((o) => (
        <button
          type="button"
          key={String(o.v)}
          role="radio"
          aria-checked={value === o.v}
          className="seg__opt"
          onClick={() => {
            if (value === o.v) return;
            play("select");
            onChange(o.v);
          }}
          {...focusable("control", `seg:${id}:${o.v}`)}
        >
          {o.label}
        </button>
      ))}
    </NavZone>
  );
}
