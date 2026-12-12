import type { ReactNode } from "react";

export type MetricTone = "ok" | "warn" | "bad" | "neutral" | "unknown";

/**
 * Instrumento de Quick Resume: título, valor principal con unidad, indicador y línea secundaria.
 * `ratio` dibuja la barra (0–1); sin medición se dice («no disponible») y no se dibuja barra.
 */
export function MetricCard({
  title,
  value,
  unit,
  ratio,
  tone = "neutral",
  detail,
  icon,
}: {
  title: string;
  value: string | null;
  unit?: string;
  ratio?: number | null;
  tone?: MetricTone;
  detail?: ReactNode;
  icon?: ReactNode;
}) {
  return (
    <div className={`metric metric--${value == null ? "unknown" : tone}`}>
      <span className="metric__title">
        {icon}
        {title}
      </span>
      <span className="metric__value num">
        {value ?? "No disponible"}
        {value != null && unit && <span className="metric__unit">{unit}</span>}
      </span>
      {ratio != null && value != null ? (
        <span className="metric__bar" aria-hidden>
          <span style={{ transform: `scaleX(${Math.min(1, Math.max(0, ratio))})` }} />
        </span>
      ) : (
        <span className="metric__bar metric__bar--none" aria-hidden />
      )}
      {detail && <span className="metric__detail">{detail}</span>}
    </div>
  );
}
