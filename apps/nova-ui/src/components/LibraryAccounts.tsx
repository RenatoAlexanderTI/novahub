import { useEffect, useState } from "react";
import { CheckCircle2, KeyRound, LogOut, RefreshCw, ShieldAlert } from "lucide-react";

import { Button } from "./ui/Button";
import { SettingsGroup, SettingsRow } from "./ui/SettingsRow";
import { Toggle } from "./ui/Toggle";
import { NavZone, focusable } from "../nav";
import { relative } from "../lib/format";
import { request } from "../lib/transport";
import type { AccountStatus } from "../lib/types";
import { useStore } from "../state/store";

const STATE_TEXT: Record<AccountStatus["state"], string> = {
  NOT_CONFIGURED: "Sin conectar",
  SYNCING: "Sincronizando…",
  SYNCED: "Sincronizada",
  DISCONNECTED: "Desconectada",
  AUTH_ERROR: "Error de autenticación",
  PRIVATE: "Biblioteca privada",
  PARTIAL: "Datos parcialmente disponibles",
  ERROR: "Error temporal",
  CLIENT_MISSING: "Launcher no instalado",
};

function StatusLine({ a }: { a: AccountStatus }) {
  const bad = a.state === "AUTH_ERROR" || a.state === "ERROR" || a.state === "PRIVATE";
  return (
    <div className={`acct__status${bad ? " acct__status--bad" : ""}`} aria-live="polite">
      <p className="acct__state">
        {a.state === "SYNCED" ? <CheckCircle2 size={16} /> : bad ? <ShieldAlert size={16} /> : null}
        <strong>{STATE_TEXT[a.state]}</strong>
        {a.count != null && <span>· {a.count} juegos</span>}
        {a.synced_at && <span>· {relative(a.synced_at).toLowerCase()}</span>}
      </p>
      {a.detail && <p className="setting__hint">{a.detail}</p>}
      <p className="setting__hint">Origen: {a.origin}</p>
      {a.family && (
        <p className="setting__hint">
          <strong>Steam Families:</strong> {a.family.detail} Los préstamos instalados en este PC se reconocen siempre por el manifiesto de Steam.
        </p>
      )}
    </div>
  );
}

/**
 * Bibliotecas de las cuentas. La clave Web API de Steam se escribe aquí una vez y va al almacén
 * seguro de Windows (Administrador de credenciales) a través del agente; la interfaz nunca la vuelve
 * a recibir (solo ve sus 4 últimos caracteres).
 */
export function LibraryAccounts() {
  const { accounts, refreshAccounts, run, notify, syncLibrary, scanning } = useStore();
  const steam = accounts?.accounts.find((a) => a.source === "STEAM");
  const epic = accounts?.accounts.find((a) => a.source === "EPIC");
  const local = accounts?.steam_local_accounts ?? [];
  const [steamId, setSteamId] = useState("");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void refreshAccounts();
  }, [refreshAccounts]);
  useEffect(() => {
    if (!steamId) setSteamId(steam?.account ?? local.find((l) => l.most_recent)?.steam_id ?? "");
  }, [steam?.account, local, steamId]);

  const connect = async () => {
    setBusy(true);
    const r = await run(() => request<AccountStatus>({ method: "steam_connect", params: { steam_id: steamId.trim(), api_key: key.trim() || null } }));
    setBusy(false);
    setKey("");
    if (r) notify(r.state === "SYNCED" ? `Biblioteca de Steam conectada: ${r.count ?? 0} juegos.` : r.detail, r.state === "SYNCED" ? "ok" : "error");
    void refreshAccounts();
  };
  const disconnect = async () => {
    const r = await run(() => request({ method: "steam_disconnect" }));
    if (r) notify("Steam desconectada: la clave se borró del almacén de Windows. Los juegos instalados siguen en la biblioteca.", "ok");
    void refreshAccounts();
  };
  const setEpic = async (enabled: boolean) => {
    await run(() => request({ method: "epic_library_enabled", params: { enabled } }));
    void refreshAccounts();
  };

  const steamConfigured = !!steam?.key_hint && !!steam?.account;
  return (
    <>
      <p className="settings__lede">
        NOVA muestra tus juegos instalados y, si conectas tus cuentas, también los que tienes en ellas sin instalar. Instalar siempre lo hace el cliente oficial (Steam o el
        Epic Games Launcher). NOVA nunca pide ni guarda contraseñas.
      </p>
      <div className="input-row acct__top">
        <Button icon={<RefreshCw size={16} className={scanning ? "spin" : ""} />} onClick={() => syncLibrary(true)} disabled={scanning} focusKey="acct:sync">
          {scanning ? "Actualizando…" : "Actualizar biblioteca ahora"}
        </Button>
      </div>

      <SettingsGroup title="Steam">
        {steam && <StatusLine a={steam} />}
        <SettingsRow
          title="Cuenta (SteamID64)"
          stack
          hint={local.length > 0 ? "Cuentas que han iniciado sesión en el Steam de este PC:" : "Número de 17 cifras que empieza por 7656119 (aparece en la URL de tu perfil)."}
        >
          {local.length > 0 && (
            <NavZone id="acct-steam-local" axis="x" className="acct__local">
              {local.map((l) => (
                <button
                  key={l.steam_id}
                  type="button"
                  className="btn btn--sm btn--glass"
                  aria-pressed={steamId === l.steam_id}
                  onClick={() => setSteamId(l.steam_id)}
                  {...focusable("button", `acct:local:${l.steam_id}`)}
                >
                  {l.persona_name || l.steam_id}
                </button>
              ))}
            </NavZone>
          )}
          <input className="input mono" value={steamId} onChange={(e) => setSteamId(e.target.value)} inputMode="numeric" spellCheck={false} aria-label="SteamID64" {...focusable("field", "acct:steamid")} />
        </SettingsRow>
        <SettingsRow
          title="Clave Web API de Steam"
          stack
          hint={
            <>
              Créala con tu cuenta en <span className="mono">steamcommunity.com/dev/apikey</span> (32 caracteres). Se guarda en el Administrador de credenciales de Windows, no en
              NOVA. {steam?.key_hint ? `Guardada: ${steam.key_hint}. Déjala vacía para conservarla.` : ""}
            </>
          }
        >
          <input
            className="input mono"
            type="password"
            autoComplete="off"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={steam?.key_hint ?? "Clave Web API"}
            spellCheck={false}
            aria-label="Clave Web API de Steam"
            {...focusable("field", "acct:key")}
          />
        </SettingsRow>
        <p className="setting__hint">
          La API oficial de Steam solo devuelve tu biblioteca si en tu perfil de Steam, Privacidad → «Detalles de juegos» está en «Público». Si no, NOVA lo indicará y seguirá
          mostrando tus juegos instalados.
        </p>
        <NavZone id="acct-steam-actions" axis="x" className="input-row">
          <Button icon={<KeyRound size={16} />} onClick={connect} busy={busy} disabled={busy || !steamId.trim() || (!key.trim() && !steam?.key_hint)} focusKey="acct:connect">
            {steamConfigured ? "Guardar y sincronizar" : "Conectar Steam"}
          </Button>
          {steamConfigured && (
            <Button variant="quiet" icon={<LogOut size={16} />} onClick={disconnect} focusKey="acct:disconnect">
              Desconectar
            </Button>
          )}
        </NavZone>
      </SettingsGroup>

      <SettingsGroup title="Epic Games">
        {epic && <StatusLine a={epic} />}
        <SettingsRow
          title="Usar la biblioteca del Epic Games Launcher"
          hint="Epic no ofrece una API pública para consultar tu biblioteca. NOVA lee, sin credenciales, la caché que guarda el Epic Games Launcher de este PC con la cuenta que tenga iniciada. Esos juegos se marcan como «según el launcher», no como confirmados por Epic."
        >
          <Toggle on={epic?.state !== "DISCONNECTED"} onChange={setEpic} label="Biblioteca del Epic Games Launcher" focusKey="acct:epic" disabled={epic?.state === "CLIENT_MISSING"} />
        </SettingsRow>
        {accounts && !accounts.epic_protocol && <p className="setting__hint">El protocolo del Epic Games Launcher no está registrado en este PC: para jugar o instalar hace falta el launcher.</p>}
      </SettingsGroup>
    </>
  );
}
