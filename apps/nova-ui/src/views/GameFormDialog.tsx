import { useEffect, useId, useState } from "react";
import { FileSearch, FolderSearch, ImagePlus, ShieldAlert } from "lucide-react";
import { focusable } from "../nav";
import { Select } from "../components/ui/Select";

import { Dialog } from "../components/Dialog";
import { ALL_SOURCES, SOURCE_META } from "../lib/format";
import { NovaError, canPickFiles, pickFile, request } from "../lib/transport";
import type { CustomGameInput, Game, SourceKind, TargetInfo } from "../lib/types";
import { useStore } from "../state/store";

const KIND_LABEL: Record<TargetInfo["kind"], string> = {
  EXECUTABLE: "Ejecutable",
  SHORTCUT: "Acceso directo",
  SCRIPT: "Script",
  URI: "Protocolo de lanzamiento",
  UNSUPPORTED: "No admitido",
};

const IMAGE_FILTER = [{ name: "Imágenes", extensions: ["png", "jpg", "jpeg", "webp"] }];

function Field({ label, hint, children }: { label: string; hint?: string; children: (id: string) => React.ReactNode }) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id} className="field__label">
        {label}
      </label>
      {children(id)}
      {hint && <p className="field__hint">{hint}</p>}
    </div>
  );
}

/** Alta y edición de juegos. Personalizados: todo. Detectados: nombre, origen y portada. */
export function GameFormDialog({ game, onClose }: { game?: Game; onClose: () => void }) {
  const { notify, navigate } = useStore();
  const isCustom = !game || game.source === "CUSTOM";
  const launch = game?.launch;
  const [target, setTarget] = useState(() =>
    !launch ? "" : launch.kind === "URI" ? launch.uri : launch.path,
  );
  const [name, setName] = useState(game?.name ?? "");
  const [args, setArgs] = useState(() => (launch && "args" in launch ? launch.args.map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(" ") : ""));
  const [workingDir, setWorkingDir] = useState(() => (launch && "working_dir" in launch ? launch.working_dir ?? "" : ""));
  const [source, setSource] = useState<SourceKind | "AUTO">(game?.source_override ?? (isCustom ? "CUSTOM" : "AUTO"));
  const [cover, setCover] = useState("");
  const [info, setInfo] = useState<TargetInfo | null>(null);
  const [confirmScript, setConfirmScript] = useState(false);
  const [confirmUri, setConfirmUri] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  // Inspección del destino mientras se escribe (sin modificar nada).
  useEffect(() => {
    if (!isCustom) return;
    const t = target.trim();
    if (!t) {
      setInfo(null);
      return;
    }
    const h = window.setTimeout(async () => {
      try {
        const i = await request<TargetInfo>({ method: "custom_inspect", params: { target: t } });
        setInfo(i);
        setConfirmScript(false);
        setConfirmUri(false);
        if (!name.trim() && i.suggested_name) setName(i.suggested_name);
      } catch {
        setInfo(null);
      }
    }, 280);
    return () => window.clearTimeout(h);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target, isCustom]);

  const takesArgs = info?.kind === "EXECUTABLE" || info?.kind === "SCRIPT";

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setSaving(true);
    try {
      if (isCustom) {
        const input: CustomGameInput = {
          name,
          target,
          args: takesArgs ? args : "",
          working_dir: takesArgs && workingDir.trim() ? workingDir : null,
          source_override: source === "AUTO" || source === "CUSTOM" ? null : source,
          cover_path: cover.trim() || null,
          confirm_script: confirmScript,
          confirm_uri: confirmUri,
        };
        const saved = game
          ? await request<Game>({ method: "custom_update", params: { id: game.id, input } })
          : await request<Game>({ method: "custom_add", params: { input } });
        notify(game ? "Cambios guardados." : `${saved.name} se añadió a tu biblioteca.`, "ok");
        if (!game) navigate({ name: "game", id: saved.id });
      } else if (game) {
        const trimmed = name.trim();
        const resetName = !trimmed || trimmed === game.detected_name;
        await request<Game>({
          method: "game_update",
          params: {
            id: game.id,
            patch: {
              ...(resetName ? { reset_name: true } : { name: trimmed }),
              ...(source === "AUTO" ? { reset_source: true } : { source_override: source }),
            },
          },
        });
        if (cover.trim()) await request<Game>({ method: "game_set_cover", params: { id: game.id, path: cover.trim() } });
        notify("Cambios guardados.", "ok");
      }
      onClose();
    } catch (err) {
      setError(err instanceof NovaError ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const browseTarget = async () => {
    const p = await pickFile({
      title: "Elige el juego",
      filters: [{ name: "Juegos y accesos directos", extensions: ["exe", "lnk", "bat", "cmd"] }],
    });
    if (p) setTarget(p);
  };

  const blocked = info && (info.kind === "UNSUPPORTED" || !info.exists);
  const needsConfirm = (info?.kind === "SCRIPT" && !confirmScript) || (info?.kind === "URI" && info.needs_confirmation && !confirmUri);

  return (
    <Dialog
      title={game ? `Editar ${game.name}` : "Añadir juego"}
      onClose={onClose}
      width={640}
      footer={
        <>
          <button type="button" className="btn" onClick={onClose} {...focusable("button")}>
            Cancelar
          </button>
          <button type="submit" form="game-form" className="btn btn--primary" disabled={saving || (isCustom && (!!blocked || !!needsConfirm || !target.trim()))} {...focusable("button")}>
            {saving ? "Guardando…" : game ? "Guardar cambios" : "Añadir a la biblioteca"}
          </button>
        </>
      }
    >
      <form id="game-form" className="form" onSubmit={submit}>
        {isCustom && (
          <Field
            label="Juego"
            hint="Un .exe, un acceso directo .lnk, un script .bat/.cmd o un protocolo como steam://rungameid/730."
          >
            {(id) => (
              <div className="input-row">
                <input id={id} className="input mono" value={target} onChange={(e) => setTarget(e.target.value)} placeholder="C:\Juegos\MiJuego\juego.exe" spellCheck={false} {...focusable("field", "form:target", { autoFocus: true })} />
                {canPickFiles && (
                  <button type="button" className="btn" onClick={browseTarget} {...focusable("button")}>
                    <FileSearch size={17} /> Examinar
                  </button>
                )}
              </div>
            )}
          </Field>
        )}

        {isCustom && info && (
          <div className={`inspect ${blocked ? "inspect--bad" : ""}`}>
            <span className="inspect__kind">{KIND_LABEL[info.kind]}</span>
            {info.message && <span className="inspect__msg">{info.message}</span>}
          </div>
        )}

        {isCustom && info?.kind === "SCRIPT" && info.script_preview != null && (
          <div className="script">
            <p className="script__warn">
              <ShieldAlert size={16} /> Este script ejecutará los comandos de abajo cada vez que pulses Jugar. Revísalo antes de aceptarlo.
            </p>
            <pre className="script__code">{info.script_preview}</pre>
            <label className="check">
              <input type="checkbox" checked={confirmScript} onChange={(e) => setConfirmScript(e.target.checked)} {...focusable("control")} />
              He revisado el script y confío en él
            </label>
          </div>
        )}

        {isCustom && info?.kind === "URI" && info.needs_confirmation && (
          <label className="check">
            <input type="checkbox" checked={confirmUri} onChange={(e) => setConfirmUri(e.target.checked)} {...focusable("control")} />
            Confío en este protocolo y quiero usarlo para lanzar el juego
          </label>
        )}

        <Field label="Nombre" hint={!isCustom && game?.detected_name ? `Nombre detectado: ${game.detected_name}. Déjalo vacío para usarlo.` : undefined}>
          {(id) => <input id={id} className="input" value={name} onChange={(e) => setName(e.target.value)} placeholder={game?.detected_name ?? "Nombre del juego"} {...focusable("field")} />}
        </Field>

        {isCustom && takesArgs && (
          <div className="form__two">
            <Field label="Argumentos" hint='Opcional. Usa comillas para valores con espacios: --perfil "Jugador 1"'>
              {(id) => <input id={id} className="input mono" value={args} onChange={(e) => setArgs(e.target.value)} spellCheck={false} {...focusable("field")} />}
            </Field>
            <Field label="Carpeta de trabajo" hint="Opcional. Por defecto, la carpeta del ejecutable.">
              {(id) => (
                <div className="input-row">
                  <input id={id} className="input mono" value={workingDir} onChange={(e) => setWorkingDir(e.target.value)} spellCheck={false} {...focusable("field")} />
                  {canPickFiles && (
                    <button
                      type="button"
                      className="btn btn--icon"
                      aria-label="Elegir carpeta"
                      onClick={async () => {
                        const p = await pickFile({ title: "Carpeta de trabajo", directory: true });
                        if (p) setWorkingDir(p);
                      }}
                    >
                      <FolderSearch size={17} />
                    </button>
                  )}
                </div>
              )}
            </Field>
          </div>
        )}

        <div className="form__two">
          <Field label="Origen" hint="La etiqueta que verás en la biblioteca.">
            {(id) => (
              <span id={id}>
                <Select<SourceKind | "AUTO">
                  className="select--block"
                  label="Origen"
                  value={source}
                  onChange={setSource}
                  focusKey="form:source"
                  options={[...(isCustom ? [] : [{ v: "AUTO" as const, label: `Detectado (${game?.source})` }]), ...ALL_SOURCES.filter((s) => isCustom || s !== game?.source).map((s) => ({ v: s, label: SOURCE_META[s].label }))]}
                />
              </span>
            )}
          </Field>
          <Field label="Portada" hint="PNG, JPG o WebP. Proporción 2:3 recomendada.">
            {(id) => (
              <div className="input-row">
                <input id={id} className="input mono" value={cover} onChange={(e) => setCover(e.target.value)} placeholder={game?.artwork.some((a) => a.kind === "COVER") ? "Mantener la actual" : "Sin portada"} spellCheck={false} {...focusable("field")} />
                {canPickFiles && (
                  <button
                    type="button"
                    className="btn btn--icon"
                    aria-label="Elegir imagen"
                    onClick={async () => {
                      const p = await pickFile({ title: "Portada", filters: IMAGE_FILTER });
                      if (p) setCover(p);
                    }}
                  >
                    <ImagePlus size={17} />
                  </button>
                )}
              </div>
            )}
          </Field>
        </div>

        {error && (
          <p className="form__error" role="alert">
            {error}
          </p>
        )}
      </form>
    </Dialog>
  );
}
