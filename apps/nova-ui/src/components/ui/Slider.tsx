import { useEffect, useRef } from "react";

import { focusable } from "../../nav";
import { play } from "../../lib/sound";

/**
 * Deslizante propio (role="slider"). Con el mando o el teclado, izquierda/derecha lo ajustan
 * (protocolo `nova-adjust` del motor); con el ratón se arrastra. Nunca aparece el control nativo.
 */
export function Slider({
  value,
  onChange,
  label,
  min = 0,
  max = 100,
  step = 5,
  format = (v) => `${v} %`,
  focusKey,
}: {
  value: number;
  onChange: (v: number) => void;
  label: string;
  min?: number;
  max?: number;
  step?: number;
  format?: (v: number) => string;
  focusKey?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const val = useRef(value);
  val.current = value;
  const set = (v: number) => {
    const c = Math.min(max, Math.max(min, Math.round(v / step) * step));
    if (c !== val.current) {
      play("move");
      onChange(c);
    }
  };
  useEffect(() => {
    const el = ref.current!;
    const onAdjust = (e: Event) => set(val.current + (e as CustomEvent<number>).detail * step);
    el.addEventListener("nova-adjust", onAdjust);
    return () => el.removeEventListener("nova-adjust", onAdjust);
  });
  const fromPointer = (x: number) => {
    const r = ref.current!.querySelector(".slider__track")!.getBoundingClientRect();
    set(min + ((x - r.left) / r.width) * (max - min));
  };
  const pct = ((value - min) / (max - min)) * 100;
  return (
    <div
      ref={ref}
      className="slider"
      role="slider"
      tabIndex={-1}
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      aria-valuetext={format(value)}
      style={{ "--pct": pct } as React.CSSProperties}
      onPointerDown={(e) => {
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
        fromPointer(e.clientX);
      }}
      onPointerMove={(e) => e.buttons === 1 && fromPointer(e.clientX)}
      {...focusable("control", focusKey, { adjust: true })}
    >
      <span className="slider__track" aria-hidden>
        <span className="slider__fill" />
        <span className="slider__thumb" />
      </span>
      <span className="slider__value num">{format(value)}</span>
    </div>
  );
}
