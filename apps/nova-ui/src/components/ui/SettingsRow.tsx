import type { ReactNode } from "react";

/** Grupo de ajustes con título (rótulo de atlas) y filas separadas por un filete. */
export function SettingsGroup({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section className="sgroup">
      {title && <h3 className="sgroup__title">{title}</h3>}
      <div className="sgroup__rows">{children}</div>
    </section>
  );
}

/** Fila de ajuste: nombre y descripción breve a la izquierda, control a la derecha. */
export function SettingsRow({ title, hint, children, stack }: { title: string; hint?: ReactNode; children: ReactNode; stack?: boolean }) {
  return (
    <div className={`setting${stack ? " setting--stack" : ""}`}>
      <div className="setting__text">
        <span className="setting__title">{title}</span>
        {hint && <span className="setting__hint">{hint}</span>}
      </div>
      <div className="setting__control">{children}</div>
    </div>
  );
}
