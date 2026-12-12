import { AlertTriangle, Check, Info, X } from "lucide-react";

import { useStore } from "../state/store";

export function Toasts() {
  const { toasts, dismiss } = useStore();
  return (
    <div className="toasts" role="status" aria-live="polite">
      {toasts.map((t) => (
        <div key={t.id} className={`toast toast--${t.tone}`}>
          {t.tone === "error" ? <AlertTriangle size={17} /> : t.tone === "ok" ? <Check size={17} /> : <Info size={17} />}
          <span>{t.text}</span>
          <button className="toast__x" aria-label="Cerrar aviso" onClick={() => dismiss(t.id)}>
            <X size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}
