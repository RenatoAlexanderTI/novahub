import { useState } from "react";
import { HardDrive, Pencil, Play, Plus, Trash2 } from "lucide-react";

import { NavZone, focusable } from "../../nav";
import { bytes, relative } from "../../lib/format";
import { play } from "../../lib/sound";
import { NovaError, request } from "../../lib/transport";
import type { Game, QrxGame, SavedStateRow, Session } from "../../lib/types";
import { useGameActions } from "../../state/actions";
import { useStore } from "../../state/store";
import { Button } from "../ui/Button";
import { Select } from "../ui/Select";
import { Modal } from "../ui/Modal";

const AUTOSAVE = [0, 5, 10, 15, 30, 60];
const KIND_LABEL: Record<SavedStateRow["kind"], string> = { NAMED: "Guardado por ti", AUTO: "Automático", BACKUP: "Copia de la partida anterior" };

/**
 * Estados guardados en disco de un juego de emulador: guardar con nombre, continuar, renombrar y
 * borrar (siempre con confirmación). Los juegos de Windows no pueden tenerlos y se dice por qué.
 */
export function SavedStates({ game, session, data, reload }: { game: Game; session: Session | null; data: QrxGame; reload: () => void }) {
  const { run, notify, setConfirm } = useStore();
  const actions = useGameActions();
  const [naming, setNaming] = useState<{ row: SavedStateRow | null } | null>(null);

  const canSave = session?.actions.includes("save_state") ?? false;
  const open = !!session && session.state !== "SAVED" && session.state !== "ENDED" && session.state !== "FAILED";

  const remove = async (row: SavedStateRow) => {
    // El agente redacta la confirmación: sin `confirm` no borra nada.
    try {
      await request({ method: "state_delete", params: { id: row.id, confirm: false } });
    } catch (e) {
      if (!(e instanceof NovaError) || e.code !== "CONFIRM_STATE_DELETE") {
        notify((e as Error).message, "error");
        return;
      }
      play("menu-open");
      setConfirm({
        title: `¿Borrar «${row.name}»?`,
        body: e.message,
        accept: "Borrar estado",
        danger: true,
        run: async () => {
          const r = await run(() => request({ method: "state_delete", params: { id: row.id, confirm: true } }));
          if (r) notify(`Estado «${row.name}» borrado.`, "ok");
        },
      });
    }
  };

  return (
    <div className="states">
      {data.states.length === 0 ? (
        <p className="states__empty">
          {canSave ? "Todavía no has guardado ningún estado de este juego." : "Sin estados guardados. Abre el juego desde NOVA para guardar el primero."}
        </p>
      ) : (
        <ul className="states__list">
          {data.states.map((st) => (
            <li key={st.id} className="state">
              <HardDrive className="state__icon" aria-hidden />
              <div className="state__text">
                <span className="state__name">{st.name}</span>
                <span className="state__meta num">
                  {relative(st.created_at)}, {bytes(st.bytes)}. {KIND_LABEL[st.kind]}
                </span>
              </div>
              <NavZone id={`state-${st.id}`} axis="x" className="state__actions">
                <Button
                  size="sm"
                  icon={<Play size={15} fill="currentColor" />}
                  disabled={open}
                  onClick={() => actions.restoreState(game, st)}
                  focusKey={`state:${st.id}:play`}
                >
                  Continuar
                </Button>
                <Button size="sm" variant="quiet" icon={<Pencil size={16} />} label={`Cambiar el nombre de ${st.name}`} onClick={() => setNaming({ row: st })} focusKey={`state:${st.id}:rename`} />
                <Button size="sm" variant="quiet" icon={<Trash2 size={16} />} label={`Borrar ${st.name}`} onClick={() => void remove(st)} focusKey={`state:${st.id}:delete`} />
              </NavZone>
            </li>
          ))}
        </ul>
      )}
      {open && data.states.length > 0 && <p className="states__hint">Cierra o suspende el juego para continuar desde otro estado. NOVA guarda antes una copia de la partida que tengas en pausa.</p>}
      {canSave && session && (
        <NavZone id="states-new" axis="x" className="actions">
          <Button size="sm" icon={<Plus size={16} />} onClick={() => setNaming({ row: null })} focusKey="states:new">
            Guardar estado
          </Button>
        </NavZone>
      )}
      {data.tier === "QRE" && (
        <NavZone id="states-auto" axis="x" className="states__auto">
          <Select<string>
            label="Guardado automático"
            value={String(data.autosave_minutes)}
            options={AUTOSAVE.map((m) => ({ v: String(m), label: m === 0 ? "Desactivado" : `Cada ${m} minutos` }))}
            onChange={(v) => void run(() => request({ method: "qre_set_autosave", params: { minutes: Number(v) } })).then((r) => r !== undefined && reload())}
            focusKey="states:autosave"
          />
          <p className="states__hint">Vale para todos los emuladores. NOVA conserva los tres últimos automáticos de cada juego y nunca borra los que guardas tú.</p>
        </NavZone>
      )}
      {naming && (
        <NameDialog
          title={naming.row ? "Cambiar el nombre" : "Guardar estado"}
          initial={naming.row?.name ?? suggestName(data.states)}
          accept={naming.row ? "Cambiar" : "Guardar"}
          onClose={() => setNaming(null)}
          onAccept={async (name) => {
            if (naming.row) {
              const r = await run(() => request({ method: "state_rename", params: { id: naming.row!.id, name } }));
              return r !== undefined;
            }
            return session ? actions.saveState(session, name) : false;
          }}
        />
      )}
    </div>
  );
}

/** «Estado 3»: el primer número libre. Con el mando se puede aceptar sin escribir nada. */
function suggestName(states: SavedStateRow[]): string {
  const used = new Set(states.map((s) => s.name));
  let n = states.filter((s) => s.kind === "NAMED").length + 1;
  while (used.has(`Estado ${n}`)) n++;
  return `Estado ${n}`;
}

export function NameDialog({ title, initial, accept, onClose, onAccept }: { title: string; initial: string; accept: string; onClose: () => void; onAccept: (name: string) => Promise<boolean> }) {
  const [name, setName] = useState(initial);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!name.trim() || busy) return;
    setBusy(true);
    const ok = await onAccept(name.trim());
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Modal
      title={title}
      onClose={onClose}
      width={480}
      footer={
        <>
          <Button variant="quiet" onClick={onClose} focusKey="name:cancel">
            Cancelar
          </Button>
          <Button variant="star" onClick={() => void submit()} busy={busy} disabled={!name.trim() || busy} focusKey="name:accept">
            {accept}
          </Button>
        </>
      }
    >
      <label className="field">
        <span className="field__label">Nombre</span>
        <input
          className="input"
          value={name}
          maxLength={60}
          onChange={(e) => setName(e.target.value)}
          onFocus={(e) => e.target.select()}
          onKeyDown={(e) => e.key === "Enter" && void submit()}
          {...focusable("field", "name:input", { autoFocus: true })}
        />
      </label>
    </Modal>
  );
}
