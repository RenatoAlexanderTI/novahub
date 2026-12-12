import type { ReactNode } from "react";

/** Estado vacío diseñado: una constelación tenue, un título y qué hacer a continuación. */
export function EmptyState({ title, children, actions, compact }: { title: string; children?: ReactNode; actions?: ReactNode; compact?: boolean }) {
  return (
    <div className={`empty${compact ? " empty--compact" : ""}`}>
      <svg className="empty__mark" viewBox="0 0 120 48" aria-hidden>
        <path d="M8 36 L38 14 L70 26 L104 8" />
        <circle cx="8" cy="36" r="2.4" />
        <circle cx="38" cy="14" r="2" />
        <circle cx="70" cy="26" r="2.6" />
        <path className="empty__star" d="M104 0C104.4 5.3 106.7 7.6 112 8C106.7 8.4 104.4 10.7 104 16C103.6 10.7 101.3 8.4 96 8C101.3 7.6 103.6 5.3 104 0Z" />
      </svg>
      <p className="empty__title">{title}</p>
      {children && <p className="empty__text">{children}</p>}
      {actions && <div className="empty__actions">{actions}</div>}
    </div>
  );
}

/** Carga: siluetas de las piezas que van a llegar (sin barra genérica ni spinner). */
export function LoadingState({ kind = "cards", count = 6 }: { kind?: "cards" | "wide" | "rows"; count?: number }) {
  return (
    <div className={`loading loading--${kind}`} aria-busy="true" aria-label="Cargando">
      {Array.from({ length: count }, (_, i) => (
        <span key={i} className="loading__piece" style={{ animationDelay: `${i * 90}ms` }} />
      ))}
    </div>
  );
}
