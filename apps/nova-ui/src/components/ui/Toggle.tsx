import { focusable } from "../../nav";
import { play } from "../../lib/sound";

/** Interruptor (role="switch"). El texto de estado acompaña al color: nunca solo color. */
export function Toggle({ on, onChange, label, focusKey, disabled }: { on: boolean; onChange: (v: boolean) => void; label: string; focusKey?: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      className="toggle"
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      onClick={() => {
        play("select");
        onChange(!on);
      }}
      {...focusable("control", focusKey)}
    >
      <span className="toggle__track" aria-hidden>
        <span className="toggle__knob" />
      </span>
      <span className="toggle__text">{on ? "Activado" : "Desactivado"}</span>
    </button>
  );
}
