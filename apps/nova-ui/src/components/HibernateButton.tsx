import { useEffect, useState } from "react";
import { AlertTriangle, Moon } from "lucide-react";

import { Button } from "./ui/Button";
import { Modal } from "./ui/Modal";
import { hibernateNow, hibernatePrompt } from "../lib/hibernate";
import { play } from "../lib/sound";
import { request } from "../lib/transport";
import type { PowerState } from "../lib/types";
import { useStore } from "../state/store";

/** Disponibilidad de la hibernación según NOVA Agent (`null` mientras se consulta o sin agente). */
export function useHibernateSupport(): PowerState["hibernate"] | null {
  const [h, setH] = useState<PowerState["hibernate"] | null>(null);
  useEffect(() => {
    request<PowerState>({ method: "power_state" })
      .then((p) => setH(p.hibernate ?? null))
      .catch(() => setH(null));
  }, []);
  return h;
}

/**
 * «Hibernar» (NOVA HUB): Windows guarda la memoria en el disco y apaga el equipo; los juegos
 * suspendidos y abiertos siguen donde estaban al encenderlo. Pregunta antes con el texto del agente.
 */
export function HibernateButton({ focusKey, variant = "glass" }: { focusKey: string; variant?: "glass" | "quiet" }) {
  const { notify } = useStore();
  const [ask, setAsk] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);

  const open = async () => {
    setBusy(true);
    const r = await hibernatePrompt();
    setBusy(false);
    if (r.ok) setAsk(r.message);
    else {
      play("qr-error");
      notify(r.message, "error");
    }
  };
  const confirm = async () => {
    setBusy(true);
    try {
      await hibernateNow();
      setDone(true);
      play("confirm");
    } catch (e) {
      play("qr-error");
      notify((e as Error).message, "error");
      setAsk(null);
    } finally {
      setBusy(false);
    }
  };
  const close = () => {
    setAsk(null);
    setDone(false);
  };

  return (
    <>
      <Button variant={variant} icon={<Moon size={18} />} onClick={open} busy={busy && !ask} focusKey={focusKey}>
        Hibernar
      </Button>
      {ask && (
        <Modal
          title={done ? "Hibernando…" : "¿Hibernar el equipo?"}
          onClose={close}
          footer={
            done ? null : (
              <>
                <Button variant="quiet" onClick={close} focusKey="hibernate:cancel">
                  Cancelar
                </Button>
                <Button variant="star" icon={<Moon size={18} />} onClick={confirm} busy={busy} autoFocus focusKey="hibernate:confirm">
                  Hibernar
                </Button>
              </>
            )
          }
        >
          {done ? (
            <p>Windows se está hibernando. Al encender el equipo, vuelve a NOVA: tus juegos estarán en Quick Resume.</p>
          ) : (
            <>
              <p>{ask}</p>
              <p className="muted">
                <AlertTriangle size={14} /> Apagar o reiniciar en lugar de hibernar cerraría los juegos suspendidos.
              </p>
            </>
          )}
        </Modal>
      )}
    </>
  );
}
