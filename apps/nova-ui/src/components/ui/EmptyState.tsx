import type { ReactNode } from "react";

/** Estado vacío: un título y qué hacer a continuación. */
export function EmptyState({ title, children, actions, compact }: { title: string; children?: ReactNode; actions?: ReactNode; compact?: boolean }) {
  return (
    <div className={`empty${compact ? " empty--compact" : ""}`}>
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
