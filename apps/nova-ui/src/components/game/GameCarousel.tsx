import type { ReactNode } from "react";

import { NavZone } from "../../nav";

/**
 * Fila horizontal de tarjetas (carrusel). Zona de eje x: izquierda/derecha la recorren, arriba y
 * abajo salen a la fila vecina; el motor desplaza la fila para que la tarjeta enfocada quede entera
 * a la vista. Los bordes se funden cuando hay más tarjetas fuera de la vista.
 */
export function GameCarousel({ id, title, count, aside, variant = "cover", children }: { id: string; title: string; count?: number; aside?: ReactNode; variant?: "cover" | "session"; children: ReactNode }) {
  return (
    <section className={`carousel carousel--${variant}`} aria-label={title}>
      <header className="carousel__head">
        <h2 className="carousel__title">
          {title}
          {count != null && <span className="carousel__count num">{count}</span>}
        </h2>
        {aside}
      </header>
      <NavZone id={id} axis="x" className="carousel__strip">
        {children}
      </NavZone>
    </section>
  );
}

/** Cuadrícula de tarjetas que se adapta al ancho disponible (más columnas en pantallas anchas). */
export function GameGrid({ id, children, label }: { id: string; children: ReactNode; label: string }) {
  return (
    <NavZone id={id} axis="grid" className="ggrid" role="list" aria-label={label}>
      {children}
    </NavZone>
  );
}
