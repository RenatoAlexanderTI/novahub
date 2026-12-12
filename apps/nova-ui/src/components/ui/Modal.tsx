import type { ReactNode } from "react";
import { X } from "lucide-react";
import { createPortal } from "react-dom";

import { FocusScope } from "../../nav";
import { Button } from "./Button";

/**
 * Ventana modal de NOVA (confirmaciones, historial, formularios). No usa <dialog> nativo: es un
 * ámbito del motor de foco (el foco no sale, B/Escape cierran, el foco vuelve a quien la abrió) y
 * el anillo único se dibuja encima como en el resto de la app.
 */
export function Modal({
  title,
  onClose,
  children,
  footer,
  width = 620,
  tone,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  width?: number;
  tone?: "danger";
}) {
  return createPortal(
    <div className="modal-layer" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <FocusScope onCancel={onClose} label={title} role={tone === "danger" ? "alertdialog" : "dialog"} className={`modal${tone ? ` modal--${tone}` : ""}`} style={{ width: `min(calc(${width} * var(--u)), calc(100vw - 48px))` }}>
        <header className="modal__head">
          <h2 className="modal__title">{title}</h2>
          <Button variant="quiet" size="sm" icon={<X size={18} />} label="Cerrar" onClick={onClose} />
        </header>
        <div className="modal__body">{children}</div>
        {footer && <footer className="modal__foot">{footer}</footer>}
      </FocusScope>
    </div>,
    document.body,
  );
}
