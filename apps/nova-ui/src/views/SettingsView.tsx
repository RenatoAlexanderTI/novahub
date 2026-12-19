import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, CheckCircle2, CircleSlash, Eye, Gamepad2, Play, RefreshCw } from "lucide-react";

import { Cover } from "../components/Cover";
import { Button } from "../components/ui/Button";
import { PadCombo, PadGlyph } from "../components/ui/PadGlyph";
import { Segmented } from "../components/ui/Segmented";
import { SettingsGroup, SettingsRow } from "../components/ui/SettingsRow";
import { Slider as NovaSlider } from "../components/ui/Slider";
import { Toggle } from "../components/ui/Toggle";
import { NavZone, focusable } from "../nav";
import { SourceBadge } from "../components/SourceBadge";
import { LibraryAccounts } from "../components/LibraryAccounts";
import { HibernateButton } from "../components/HibernateButton";
import { GpuLab } from "../components/GpuLab";
import { bytes, relative } from "../lib/format";
import { HOME_MODULES, setPrefs, setSoundPrefs, usePrefs, type Accent, type Density, type Motion } from "../lib/prefs";
import { play, preview, type SoundName } from "../lib/sound";
import { nativePadCount, onPadPresence, onPadState } from "../lib/pad";
import { NovaError, request, useFullscreen, windowControls } from "../lib/transport";
import type { Game, HotkeyStatus, PowerState, ResourceProfile, StartupMode } from "../lib/types";
import { useStore } from "../state/store";

type SectionId = "general" | "appearance" | "controllers" | "audio" | "quick-resume" | "power" | "memory" | "library" | "integrations" | "performance" | "gpu-lab" | "about";

const SECTIONS: { id: SectionId; label: string }[] = [
  { id: "general", label: "General" },
  { id: "appearance", label: "Apariencia" },
  { id: "controllers", label: "Mandos" },
  { id: "audio", label: "NOVA Sound" },
  { id: "quick-resume", label: "Quick Resume" },
  { id: "power", label: "Energía y continuidad" },
  { id: "memory", label: "Memoria" },
  { id: "library", label: "Biblioteca y cuentas" },
  { id: "integrations", label: "Integraciones" },
  { id: "performance", label: "Rendimiento" },
  { id: "gpu-lab", label: "Laboratorio de VRAM" },
  { id: "about", label: "Acerca de NOVA" },
];

export function SettingsView({ section }: { section?: string }) {
  const initial = (SECTIONS.find((s) => s.id === section)?.id ?? "general") as SectionId;
  const [active, setActive] = useState<SectionId>(initial);
  useEffect(() => {
    if (section && SECTIONS.some((s) => s.id === section)) setActive(section as SectionId);
  }, [section]);
  const label = SECTIONS.find((s) => s.id === active)?.label;

  return (
    <div className="page settings">
      <aside className="rail" aria-label="Secciones de ajustes">
        <h1 className="rail__title">Ajustes</h1>
        <NavZone id="settings-nav" axis="y" as="nav" className="rail__nav">
        <ul className="catlist">
          {SECTIONS.map((s) => (
            <li key={s.id}>
              <button
                className="cat"
                aria-current={active === s.id ? "true" : undefined}
                onClick={() => {
                  if (active !== s.id) play("tab");
                  setActive(s.id);
                }}
                onFocus={() => setActive(s.id)}
                {...focusable("item", `set:${s.id}`)}
              >
                <span className="cat__label">{s.label}</span>
              </button>
            </li>
          ))}
        </ul>
        </NavZone>
      </aside>
      <NavZone id="settings-pane" axis="y" as="section" className="settings__pane" aria-label={label} key={active}>
        <h2 className="settings__pane-title">{label}</h2>
        {active === "general" && <General />}
        {active === "appearance" && <Appearance />}
        {active === "controllers" && <Controllers />}
        {active === "audio" && <Audio />}
        {active === "quick-resume" && <QuickResumeSettings />}
        {active === "power" && <PowerContinuity />}
        {active === "memory" && <Memory />}
        {active === "library" && <LibraryAccounts />}
        {active === "integrations" && <Integrations />}
        {active === "performance" && <Performance />}
        {active === "gpu-lab" && <GpuLab />}
        {active === "about" && <About />}
      </NavZone>
    </div>
  );
}

// ---------------------------------------------------------------- piezas comunes (sistema de diseño)

const Row = SettingsRow;

function Choice<T extends string | number>({ value, options, onChange, label }: { value: T; options: { v: T; label: string }[]; onChange: (v: T) => void; label: string }) {
  return <Segmented<T> id={label} label={label} value={value} options={options} onChange={onChange} />;
}

function Slider({ value, onChange, label }: { value: number; onChange: (v: number) => void; label: string }) {
  return <NovaSlider label={label} value={Math.round(value * 100)} onChange={(v) => onChange(v / 100)} focusKey={`slider:${label}`} />;
}

// ---------------------------------------------------------------- General

function General() {
  const { notify } = useStore();
  const [hk, setHk] = useState<{ hotkey: HotkeyStatus; default: string } | null>(null);
  const [draft, setDraft] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    request<{ hotkey: HotkeyStatus; default: string }>({ method: "switcher_config" })
      .then((c) => {
        setHk(c);
        setDraft(c.hotkey.accelerator);
      })
      .catch((e) => setErr((e as Error).message));
  }, []);

  const save = async (value: string) => {
    setSaving(true);
    setErr(null);
    try {
      const status = await request<HotkeyStatus>({ method: "switcher_set_hotkey", params: { accelerator: value } });
      setHk((h) => (h ? { ...h, hotkey: status } : h));
      setDraft(status.accelerator);
      play("confirm");
      notify(`Atajo del Switcher: ${status.accelerator}`, "ok");
    } catch (e) {
      play("qr-error");
      setErr(e instanceof NovaError ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  };
  const capture = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Tab" || e.key === "Escape" || e.key.startsWith("Arrow")) return;
    e.preventDefault();
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Win"].filter(Boolean);
    if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;
    const key = e.code === "Space" ? "Space" : e.key.length === 1 ? e.key.toUpperCase() : e.key;
    setDraft([...mods, key].join("+"));
  };

  return (
    <>
      <Row
        title="Atajo del Switcher"
        hint="Pulsa la combinación dentro del campo. NOVA comprueba que Windows no la reserve y que ninguna otra aplicación la use."
      >
        <div className="input-row">
          <input className="input mono" value={draft} onKeyDown={capture} onChange={(e) => setDraft(e.target.value)} spellCheck={false} aria-label="Atajo del Switcher" {...focusable("field")} />
          <button className="btn btn--glass" disabled={saving || !draft || draft === hk?.hotkey.accelerator} onClick={() => save(draft)} {...focusable("button")}>
            Guardar
          </button>
          {hk && hk.hotkey.accelerator !== hk.default && (
            <button className="btn btn--quiet" onClick={() => save(hk.default)} {...focusable("button")}>
              Restablecer
            </button>
          )}
        </div>
      </Row>
      {hk && (
        <p className={`status-line ${hk.hotkey.registered ? "is-ok" : "is-bad"}`}>
          {hk.hotkey.registered ? <CheckCircle2 size={15} /> : <AlertTriangle size={15} />}
          {hk.hotkey.registered ? `${hk.hotkey.accelerator} está activo.` : hk.hotkey.error ?? "El atajo no está activo."}
        </p>
      )}
      {err && (
        <p className="status-line is-bad" role="alert">
          <AlertTriangle size={15} /> {err}
        </p>
      )}
      <StartupRow />
      <FullscreenRows />
      <Row title="Abrir NOVA con el mando" hint="Configúralo en Ajustes → Mandos.">
        <span className="muted">Ver Mandos</span>
      </Row>
    </>
  );
}

/** Inicio con Windows (clave Run del usuario: sin permisos de administrador). */
function StartupRow() {
  const { notify } = useStore();
  const [mode, setMode] = useState<StartupMode | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    request<{ mode: StartupMode }>({ method: "startup_config" })
      .then((r) => setMode(r.mode))
      .catch((e) => setErr((e as Error).message));
  }, []);
  const change = async (m: StartupMode) => {
    try {
      const r = await request<{ mode: StartupMode }>({ method: "startup_set", params: { mode: m } });
      setMode(r.mode);
      setErr(null);
      play("confirm");
    } catch (e) {
      play("qr-error");
      notify((e as Error).message, "error");
    }
  };
  return (
    <Row
      title="Iniciar con Windows"
      hint={
        err ??
        "Solo agente: el atajo, el mando y los juegos suspendidos están listos sin abrir ninguna ventana. Bandeja: la interfaz queda en el área de notificación. Se puede desactivar también en Configuración de Windows → Aplicaciones → Inicio."
      }
    >
      {mode && (
        <Choice<StartupMode>
          label="Inicio con Windows"
          value={mode}
          onChange={change}
          options={[
            { v: "OFF", label: "No" },
            { v: "AGENT", label: "Solo agente" },
            { v: "TRAY", label: "Bandeja" },
            { v: "HUB", label: "Abrir NOVA" },
          ]}
        />
      )}
    </Row>
  );
}

/** Pantalla completa: al abrir (la lee la capa nativa al arrancar) y ahora mismo (F11). */
function FullscreenRows() {
  const [start, setStart] = useState<boolean | null>(null);
  const full = useFullscreen();
  useEffect(() => {
    void windowControls.startFullscreen().then(setStart).catch(() => setStart(true));
  }, []);
  return (
    <>
      <Row title="Abrir NOVA HUB en pantalla completa" hint="Pantalla completa sin bordes, sin cambiar la resolución. El Switcher (Ctrl+G) no cambia.">
        {start !== null && (
          <Toggle
            label="Abrir NOVA HUB en pantalla completa"
            on={start}
            onChange={(v) => void windowControls.startFullscreen(v).then(setStart)}
          />
        )}
      </Row>
      <Row title="Pantalla completa ahora" hint="También con F11 o con el botón de la barra superior.">
        <Toggle label="Pantalla completa ahora" on={full} onChange={() => void windowControls.toggleFullscreen()} />
      </Row>
    </>
  );
}

// ---------------------------------------------------------------- Apariencia

const ACCENTS: { v: Accent; label: string; color: string }[] = [
  { v: "nova", label: "Aurora", color: "#74dd95" },
  { v: "rose", label: "Rosa", color: "#ff8fab" },
  { v: "starlight", label: "Luz azul", color: "#9cc8ff" },
  { v: "oiii", label: "Turquesa", color: "#4fe0d3" },
  { v: "sodium", label: "Ámbar", color: "#ffc163" },
];

function Appearance() {
  const prefs = usePrefs();
  return (
    <>
      <Row title="Tema" hint="NOVA está pensada para salas a oscuras y pantallas grandes: solo tiene tema oscuro.">
        <span className="muted">Oscuro</span>
      </Row>
      <Row title="Color de acento" hint="Se usa en la marca, en los interruptores y en las barras de progreso. El foco siempre es blanco.">
        <NavZone id="seg:accent" axis="x" className="seg" role="radiogroup" aria-label="Color de acento">
          {ACCENTS.map((a) => (
            <button
              key={a.v}
              role="radio"
              aria-checked={prefs.accent === a.v}
              className="seg__opt seg__opt--swatch"
              style={{ "--swatch": a.color } as React.CSSProperties}
              onClick={() => {
                play("select");
                setPrefs({ accent: a.v });
              }}
              {...focusable("control", `seg:accent:${a.v}`)}
            >
              <span className="swatch" aria-hidden />
              {a.label}
            </button>
          ))}
        </NavZone>
      </Row>
      <Row title="Densidad de la biblioteca" hint="Portadas más grandes o más juegos por fila.">
        <Choice<Density>
          label="Densidad"
          value={prefs.density}
          onChange={(v) => setPrefs({ density: v })}
          options={[
            { v: "comfortable", label: "Cómoda" },
            { v: "compact", label: "Compacta" },
          ]}
        />
      </Row>
      <SettingsGroup title="Inicio">
        {HOME_MODULES.map((m) => (
          <Row key={m.id} title={m.label} hint={m.id === "quick-resume" ? "Cada sesión con su estado y lo que retiene." : m.id === "jump-back-in" ? "La fila principal: sesiones abiertas y últimos juegos." : m.id === "favorites" ? "Aparece cuando marcas juegos como favoritos." : "Memoria, Quick Resume, biblioteca y ajustes."}>
            <Toggle label={`Mostrar ${m.label} en Inicio`} on={prefs.home[m.id]} onChange={(v) => setPrefs({ home: { ...prefs.home, [m.id]: v } })} focusKey={`home:${m.id}`} />
          </Row>
        ))}
      </SettingsGroup>
    </>
  );
}

// ---------------------------------------------------------------- Mandos

interface PadComboCfg {
  combo: { enabled: boolean; buttons: number; hold_ms: number; action: "HUB" | "SWITCHER" };
  label: string;
  default: PadComboCfg["combo"];
  status: { active: boolean; controllers: number; error: string | null };
  buttons: { bit: number; name: string }[];
}

/** Índices del mando estándar (API Gamepad) → bits de XInput (los que lee el agente). */
const STD_TO_XINPUT: Record<number, number> = {
  0: 0x1000, // A
  1: 0x2000, // B
  2: 0x4000, // X
  3: 0x8000, // Y
  4: 0x0100, // LB
  5: 0x0200, // RB
  6: 0x0400, // LT
  7: 0x0800, // RT
  8: 0x0020, // View
  9: 0x0010, // Menu
  10: 0x0040, // LS
  11: 0x0080, // RS
  12: 0x0001,
  13: 0x0002,
  14: 0x0004,
  15: 0x0008,
};

function labelOf(bits: number, names: { bit: number; name: string }[]) {
  return names.filter((b) => bits & b.bit).map((b) => b.name).join(" + ") || "—";
}

function Controllers() {
  const { notify } = useStore();
  const prefs = usePrefs();
  const [cfg, setCfg] = useState<PadComboCfg | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [capturing, setCapturing] = useState(false);
  const [live, setLive] = useState(0);
  const [pads, setPads] = useState(nativePadCount());
  useEffect(() => onPadPresence(setPads), []);
  const raf = useRef(0);

  const load = useCallback(() => {
    request<PadComboCfg>({ method: "pad_combo_config" })
      .then(setCfg)
      .catch((e) => setErr((e as Error).message));
  }, []);
  useEffect(load, [load]);

  const save = async (combo: PadComboCfg["combo"]) => {
    setErr(null);
    try {
      const c = await request<PadComboCfg>({ method: "pad_combo_set", params: { combo } });
      setCfg(c);
      play("confirm");
      notify(combo.enabled ? `Combinación del mando: ${c.label}` : "Combinación del mando desactivada.", "ok");
    } catch (e) {
      play("qr-error");
      setErr(e instanceof NovaError ? e.message : String(e));
    }
  };

  // Captura: mantén la combinación en el mando y suéltala. Mientras tanto la interfaz ignora el
  // mando para no navegar con esas pulsaciones. Fuente: XInput nativo de NOVA HUB (los mismos
  // bits que lee el agente); en el navegador, la API Gamepad.
  const stopCapture = useRef<() => void>(() => {});
  const startCapture = () => {
    if (!cfg) return;
    play("menu-open");
    setCapturing(true);
    document.documentElement.dataset.capture = "on";
    let best = 0;
    let finished = false;
    const started = performance.now();
    let offState = () => {};
    let timer = 0;
    const finish = () => {
      if (finished) return;
      finished = true;
      offState();
      cancelAnimationFrame(raf.current);
      window.clearTimeout(timer);
      document.documentElement.dataset.capture = "off";
      setCapturing(false);
      setLive(0);
      if (best) void save({ ...cfg.combo, enabled: true, buttons: best });
      else play("back");
    };
    stopCapture.current = finish;
    const feed = (now: number) => {
      setLive(now);
      if (bitCount(now) > bitCount(best)) best = now;
      if (best && now === 0) finish();
    };
    timer = window.setTimeout(finish, 10_000);
    if (nativePadCount() > 0) {
      offState = onPadState(feed);
      return;
    }
    const loop = () => {
      if (finished) return;
      const pad = Array.from(navigator.getGamepads?.() ?? []).find((p) => p?.connected);
      let now = 0;
      pad?.buttons.forEach((b, i) => {
        if (b.pressed && STD_TO_XINPUT[i]) now |= STD_TO_XINPUT[i];
      });
      feed(now);
      if (!finished && performance.now() - started < 10_000) raf.current = requestAnimationFrame(loop);
    };
    raf.current = requestAnimationFrame(loop);
  };
  useEffect(
    () => () => {
      cancelAnimationFrame(raf.current);
      stopCapture.current();
      document.documentElement.dataset.capture = "off";
    },
    [],
  );

  return (
    <>
      <section className="padcard" aria-label="Mando">
        <span className={`padcard__icon${pads > 0 ? " is-on" : ""}`} aria-hidden>
          <Gamepad2 size={34} />
        </span>
        <div className="padcard__text">
          <p className="padcard__title">{pads > 0 ? (pads === 1 ? "Mando conectado" : `${pads} mandos conectados`) : "Ningún mando conectado"}</p>
          <p className="padcard__meta">
            <span className={`padcard__dot${pads > 0 ? " is-on" : ""}`} aria-hidden />
            {pads > 0 ? "XInput, Xbox o compatible" : "Conecta un mando XInput por USB o Bluetooth"}
            {cfg && <>. Combinación {cfg.combo.enabled ? (cfg.status.active ? "activa" : "no activa") : "desactivada"}</>}
          </p>
        </div>
        {cfg && (
          <div className="padcard__combo">
            <span className="padcard__label">Abre {cfg.combo.action === "SWITCHER" ? "el Switcher" : "NOVA HUB"}</span>
            {capturing ? <span className="padcard__listen">{live ? <PadCombo label={labelOf(live, cfg.buttons)} /> : "Mantén los botones…"}</span> : <PadCombo label={cfg.label} />}
          </div>
        )}
      </section>

      {cfg ? (
        <SettingsGroup title="Abrir NOVA con el mando">
          <Row title="Combinación del mando" hint={cfg.status.active ? "Funciona también dentro de los juegos. El botón Xbox lo reserva Windows." : cfg.status.error ?? "Desactivada."}>
            <Toggle label="Abrir NOVA con el mando" on={cfg.combo.enabled} onChange={(v) => save({ ...cfg.combo, enabled: v })} focusKey="pad:enabled" />
          </Row>
          <Row title="Combinación" hint="Pulsa «Cambiar», mantén 2 a 4 botones (View, Menu, LB, RB, un gatillo o un stick) y suéltalos.">
            <NavZone id="pad-combo" axis="x" className="input-row">
              <Button icon={<Gamepad2 size={17} />} onClick={startCapture} disabled={capturing} focusKey="pad:capture">
                {capturing ? "Escuchando el mando" : "Cambiar"}
              </Button>
              {cfg.combo.buttons !== cfg.default.buttons && (
                <Button variant="quiet" onClick={() => save({ ...cfg.combo, buttons: cfg.default.buttons })} focusKey="pad:reset">
                  Restablecer
                </Button>
              )}
            </NavZone>
          </Row>
          <Row title="Tiempo de pulsación" hint="Evita abrir NOVA sin querer mientras juegas.">
            <Choice<number>
              label="Tiempo de pulsación"
              value={cfg.combo.hold_ms}
              onChange={(v) => save({ ...cfg.combo, hold_ms: v })}
              options={[
                { v: 300, label: "0,3 s" },
                { v: 500, label: "0,5 s" },
                { v: 1000, label: "1 s" },
                { v: 1500, label: "1,5 s" },
              ]}
            />
          </Row>
          <Row title="Acción" hint="NOVA HUB en Inicio, o el Switcher para cambiar de juego.">
            <Choice<"HUB" | "SWITCHER">
              label="Qué abre"
              value={cfg.combo.action}
              onChange={(v) => save({ ...cfg.combo, action: v })}
              options={[
                { v: "HUB", label: "NOVA HUB" },
                { v: "SWITCHER", label: "Switcher" },
              ]}
            />
          </Row>
        </SettingsGroup>
      ) : (
        <p className="muted">{err ?? "Cargando…"}</p>
      )}
      {err && cfg && (
        <p className="status-line is-bad" role="alert">
          <AlertTriangle size={15} /> {err}
        </p>
      )}

      <SettingsGroup title="Respuesta">
        <Row title="Vibración" hint="Un pulso breve al entrar a un juego. Solo mandos XInput con vibración.">
          <Toggle label="Vibración" on={prefs.haptics} onChange={(v) => setPrefs({ haptics: v })} focusKey="pad:haptics" />
        </Row>
      </SettingsGroup>

      <SettingsGroup title="Controles dentro de NOVA">
        <dl className="padmap">
          {(
            [
              [["↕", "↔"], "Moverse (cruceta o stick izquierdo)"],
              [["A"], "Seleccionar"],
              [["B"], "Volver o cerrar"],
              [["X"], "Opciones del juego; en la Biblioteca, buscar"],
              [["Y"], "Jugar, reanudar o ir al juego"],
              [["LB", "RB"], "Sección anterior / siguiente"],
              [["LT", "RT"], "Desplazarse una pantalla"],
              [["Menu"], "Abrir el Switcher"],
              [["View"], "Ir a Inicio"],
            ] as [string[], string][]
          ).map(([keys, v]) => (
            <div key={v}>
              <dt>
                {keys.map((k) => (
                  <PadGlyph key={k} b={k} />
                ))}
              </dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      </SettingsGroup>
    </>
  );
}

function bitCount(n: number) {
  let c = 0;
  for (let x = n; x; x &= x - 1) c++;
  return c;
}

// ---------------------------------------------------------------- Audio

const TESTS: { name: SoundName; label: string }[] = [
  { name: "move", label: "Moverse" },
  { name: "confirm", label: "Confirmar" },
  { name: "back", label: "Volver" },
  { name: "section", label: "Cambiar de sección" },
  { name: "qr-suspended", label: "Suspendido" },
  { name: "qr-resumed", label: "Juego recuperado" },
  { name: "qr-error", label: "Error" },
  { name: "startup", label: "Inicio de NOVA" },
  { name: "game-enter", label: "Entrar a un juego" },
  { name: "game-start", label: "Juego iniciado" },
  { name: "sw-open", label: "Abrir Switcher" },
  { name: "game-switch", label: "Cambiar de juego" },
  { name: "home-return", label: "Volver a Inicio" },
];

function Audio() {
  const { sound } = usePrefs();
  return (
    <>
      <p className="settings__lede">Efectos originales de NOVA, sintetizados para este proyecto. Los cambios se aplican al instante.</p>
      <Row title="Sonidos de interfaz" hint="Interruptor general.">
        <Toggle label="Sonidos de interfaz" on={sound.enabled} onChange={(v) => setSoundPrefs({ enabled: v })} />
      </Row>
      <Row title="Navegación" hint="Moverse entre elementos, cambiar de sección o de pestaña, volver.">
        <Toggle label="Sonidos de navegación" on={sound.navigation} onChange={(v) => setSoundPrefs({ navigation: v })} />
      </Row>
      <Row title="Acciones" hint="Seleccionar, confirmar, abrir y cerrar menús y paneles.">
        <Toggle label="Sonidos de acciones" on={sound.actions} onChange={(v) => setSoundPrefs({ actions: v })} />
      </Row>
      <Row title="Quick Resume" hint="Suspender, reanudar, juego recuperado, errores y memoria insuficiente.">
        <Toggle label="Sonidos de Quick Resume" on={sound.quickResume} onChange={(v) => setSoundPrefs({ quickResume: v })} />
      </Row>
      <Row title="Sonido de inicio" hint="Al abrir NOVA HUB.">
        <Toggle label="Sonido de inicio" on={sound.startup} onChange={(v) => setSoundPrefs({ startup: v })} />
      </Row>
      <Row title="Volumen general">
        <Slider label="Volumen general" value={sound.master} onChange={(v) => setSoundPrefs({ master: v })} />
      </Row>
      <Row title="Volumen de interfaz" hint="Navegación y acciones (Quick Resume y el inicio usan el general).">
        <Slider label="Volumen de interfaz" value={sound.ui} onChange={(v) => setSoundPrefs({ ui: v })} />
      </Row>
      <h3 className="settings__sub">Probar sonidos</h3>
      <div className="actions">
        {TESTS.map((t) => (
          <button key={t.name} className="btn btn--sm btn--glass" onClick={() => preview(t.name)} {...focusable("button")}>
            <Play size={13} fill="currentColor" /> {t.label}
          </button>
        ))}
      </div>
    </>
  );
}

// ---------------------------------------------------------------- Quick Resume

function QuickResumeSettings() {
  const { qr, refreshQr, notify } = useStore();
  const max = qr?.max_native_suspended ?? 0; // 0 = automático
  const deep = qr?.policy.deep ?? true;
  const profile: ResourceProfile = qr?.policy.profile ?? "BALANCED";
  const setProfile = async (p: ResourceProfile) => {
    try {
      await request({ method: "qr_set_resource_profile", params: { profile: p } });
      await refreshQr();
    } catch (e) {
      notify((e as Error).message, "error");
    }
  };
  const setMax = async (value: number) => {
    try {
      await request({ method: "qr_set_max_suspended", params: { value } });
      await refreshQr();
    } catch (e) {
      notify((e as Error).message, "error");
    }
  };
  const setDeep = async (enabled: boolean) => {
    try {
      await request({ method: "qr_set_deep", params: { enabled } });
      await refreshQr();
    } catch (e) {
      notify((e as Error).message, "error");
    }
  };
  return (
    <>
      <Row
        title="Juegos suspendidos a la vez"
        hint="Automático: NOVA deja suspender otro juego mientras quede margen medido de memoria comprometida para el siguiente (lo que ese juego usó la última vez, o 3 GB sin mediciones, más 1,5 GB de seguridad). Nunca cierra juegos por su cuenta."
      >
        <Choice<number>
          label="Límite de sesiones en memoria"
          value={max}
          onChange={setMax}
          options={[0, 1, 2, 3, 4].map((n) => ({ v: n, label: n === 0 ? "Automático" : String(n) }))}
        />
      </Row>
      <Row
        title="Perfil de recursos"
        hint={`Margen que NOVA exige antes de suspender otro juego. Equilibrado: 1,5 GB de seguridad. Rendimiento: 3 GB y un 25 % más de reserva para el siguiente juego. Más juegos: 1 GB (nunca menos). Ahora: ${bytes(qr?.policy.safety_margin_bytes ?? 0)} de seguridad. Las reglas de seguridad (anticheat, procesos del sistema) no cambian.`}
      >
        <Choice<ResourceProfile>
          label="Perfil de recursos"
          value={profile}
          onChange={setProfile}
          options={[
            { v: "BALANCED", label: "Equilibrado" },
            { v: "PERFORMANCE", label: "Rendimiento" },
            { v: "CAPACITY", label: "Más juegos" },
          ]}
        />
      </Row>
      <Row
        title="Suspensión profunda"
        hint="Tras congelar el juego, NOVA pide a Windows que recorte su RAM residente (EmptyWorkingSet). Windows suele guardar una parte comprimida en la propia RAM, así que no se libera toda: NOVA mide unos segundos después la que quedó libre. La primera reanudación puede tardar algo más."
      >
        <Toggle label="Suspensión profunda" on={deep} onChange={setDeep} />
      </Row>
    </>
  );
}

// ---------------------------------------------------------------- Energía y continuidad

const SURVIVES: Record<string, string> = { SWITCH: "Cambiar de juego", SLEEP: "Suspensión", HIBERNATE: "Hibernación", SHUTDOWN: "Apagado" };
const POWER_EVENT: Record<string, string> = {
  AGENT_STARTED: "NOVA Agent iniciado",
  SYSTEM_SUSPENDING: "Windows se suspende",
  SYSTEM_RESUMED: "Windows reanudado",
  HIBERNATE_REQUESTED: "Hibernación pedida desde NOVA",
  HIBERNATE_FAILED: "Windows no hibernó",
  CLOCK_GAP: "Salto del reloj detectado",
  RECONCILED: "Sesiones comprobadas",
};

function yesNo(v: boolean | null | undefined, yes: string, no: string) {
  return v == null ? "no disponible" : v ? yes : no;
}

function PowerContinuity() {
  const [p, setP] = useState<PowerState | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const load = useCallback(() => {
    request<PowerState>({ method: "power_state" })
      .then((r) => {
        setP(r);
        setErr(null);
      })
      .catch((e) => setErr((e as Error).message));
  }, []);
  useEffect(() => {
    load();
    const t = window.setInterval(load, 10_000);
    return () => window.clearInterval(t);
  }, [load]);
  if (err) return <p className="status-line is-bad" role="alert"><AlertTriangle size={15} /> {err}</p>;
  if (!p) return <p className="muted">Consultando a NOVA Agent…</p>;
  const caps = p.capabilities;
  const facts: [string, string][] = [
    ["Juegos suspendidos en memoria", String(p.suspended_in_memory)],
    ["Estados guardados (emuladores)", String(p.checkpoints)],
    ["Hibernación de Windows", yesNo(caps.hibernate_enabled, "Activada", "Desactivada")],
    ["Inicio rápido de Windows", yesNo(caps.fast_startup, "Activado", "Desactivado")],
    [
      "Última comprobación",
      p.last_recovery
        ? `${relative(p.last_recovery.at)}: ${p.last_recovery.preserved} conservadas, ${p.last_recovery.lost} perdidas`
        : "sin comprobaciones en esta ejecución",
    ],
  ];
  return (
    <>
      <p className="settings__lede">
        Los juegos suspendidos en memoria sobreviven a la suspensión y a la hibernación de Windows: el proceso sigue siendo el mismo y NOVA lo comprueba al volver. Apagar o reiniciar cierra los juegos nativos, también con Inicio rápido; solo los emuladores con estados guardados verificados vuelven tras un apagado.
      </p>
      {caps.fast_startup && (
        <p className="status-line is-bad">
          <AlertTriangle size={15} /> Inicio rápido está activado: «Apagar» cierra la sesión de Windows y los juegos suspendidos se pierden. Para conservarlos usa «Hibernar» o «Suspender».
        </p>
      )}
      <dl className="facts">
        {facts.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd className="num">{v}</dd>
          </div>
        ))}
      </dl>
      <SettingsGroup title="Hibernar desde NOVA">
        <Row
          title="Hibernar el equipo"
          hint={
            p.hibernate?.available
              ? "Windows guarda la memoria en el disco y apaga el equipo. Al encenderlo, los juegos suspendidos y los abiertos siguen donde estaban; NOVA lo comprueba al volver. Es la forma de «apagar» sin perder Quick Resume."
              : p.hibernate?.reason ?? "No disponible."
          }
        >
          {p.hibernate?.available ? <HibernateButton focusKey="power:hibernate" /> : <span className="muted">No disponible</span>}
        </Row>
      </SettingsGroup>
      <SettingsGroup title="Qué sobrevive a qué">
        {p.tiers.map((t) => (
          <Row key={t.tier} title={`${t.label} (${t.tier})`} hint={t.note}>
            <span className={t.survives.length ? "" : "muted"}>{t.survives.length ? t.survives.map((x) => SURVIVES[x] ?? x).join(", ") : "Nada"}</span>
          </Row>
        ))}
      </SettingsGroup>
      {p.events.length > 0 && (
        <SettingsGroup title="Diario de energía">
          {p.events.map((e) => (
            <Row key={e.id} title={POWER_EVENT[e.kind] ?? e.kind} hint={e.kind === "RECONCILED" && e.detail ? `${String(e.detail.preserved ?? 0)} conservadas, ${String(e.detail.lost ?? 0)} perdidas` : undefined}>
              <span className="muted num">{relative(e.at)}</span>
            </Row>
          ))}
        </SettingsGroup>
      )}
      <Button variant="glass" onClick={load} icon={<RefreshCw size={16} />}>Actualizar</Button>
    </>
  );
}

// ---------------------------------------------------------------- Memoria

function Memory() {
  const { qr, metrics } = useStore();
  const m = qr?.memory ?? metrics?.system;
  const pf = m?.pagefile;
  const rows: [string, string][] = [
    ["RAM en uso", m?.ram_total_bytes != null && m.ram_available_bytes != null ? `${bytes(m.ram_total_bytes - m.ram_available_bytes)} de ${bytes(m.ram_total_bytes)}` : "no disponible"],
    ["Memoria comprometida", m?.commit_used_bytes != null && m.commit_limit_bytes != null ? `${bytes(m.commit_used_bytes)} de ${bytes(m.commit_limit_bytes)}` : "no disponible"],
    ["Pico de memoria comprometida", m?.commit_peak_bytes != null ? bytes(m.commit_peak_bytes) : "no disponible"],
    ["Caché del sistema (incluye standby)", m?.system_cache_bytes != null ? bytes(m.system_cache_bytes) : "no disponible"],
    ["VRAM dedicada en uso", m?.gpu_dedicated_used_bytes != null ? bytes(m.gpu_dedicated_used_bytes) : "no disponible"],
    [
      "Archivo de paginación",
      pf ? `${pf.system_managed === true ? "Administrado por Windows" : pf.system_managed === false ? "Tamaño fijo" : "Sin archivo"}${pf.current_bytes != null ? `, ${bytes(pf.current_bytes)}` : ""}` : "no disponible",
    ],
    ["Crecimiento posible (estimación)", pf?.growth_estimate_bytes != null ? bytes(pf.growth_estimate_bytes) : "no disponible"],
    ["Tendencia de la memoria comprometida", qr?.commit_trend_per_min != null ? `${qr.commit_trend_per_min >= 0 ? "+" : "−"}${bytes(Math.abs(qr.commit_trend_per_min))} por minuto` : "no disponible"],
    ["Memoria de NOVA Agent", qr?.nova_commit_bytes != null ? bytes(qr.nova_commit_bytes) : "no disponible"],
  ];
  return (
    <>
      <p className="settings__lede">Mediciones de NOVA Agent. NOVA no cambia el archivo de paginación ni vacía la memoria del sistema.</p>
      <dl className="facts">
        {rows.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd className="num">{v}</dd>
          </div>
        ))}
      </dl>
      {qr?.capacity && (
        <p className="status-line">
          {qr.capacity.reasons.join(" ")}
        </p>
      )}
    </>
  );
}

// ---------------------------------------------------------------- Integraciones

function Integrations() {
  const { providers, scanning, scan, hiddenGames, run, notify } = useStore();
  const unhide = async (g: Game) => {
    const r = await run(() => request<Game>({ method: "game_update", params: { id: g.id, patch: { hidden: false } } }));
    if (r) notify(`${g.name} vuelve a la biblioteca.`, "ok");
  };
  return (
    <>
      <div className="input-row">
        <button className="btn btn--glass" onClick={scan} disabled={scanning} {...focusable("button")}>
          <RefreshCw size={16} className={scanning ? "spin" : ""} /> {scanning ? "Buscando…" : "Volver a buscar juegos"}
        </button>
      </div>
      <div className="providers">
        {providers.map((p) => (
          <article key={p.source} className="provider">
            <div className="provider__top">
              <SourceBadge source={p.source} size="md" />
              {p.error ? (
                <span className="provider__state provider__state--bad">
                  <AlertTriangle size={15} /> Error
                </span>
              ) : p.presence.state === "DETECTED" ? (
                <span className="provider__state provider__state--ok">
                  <CheckCircle2 size={15} /> Detectado
                </span>
              ) : (
                <span className="provider__state">
                  <CircleSlash size={15} /> No instalado
                </span>
              )}
            </div>
            {p.presence.state === "DETECTED" && <p className="mono provider__path">{p.presence.location}</p>}
            <p className="provider__count">
              {p.games_found} {p.games_found === 1 ? "juego" : "juegos"}, último escaneo {relative(p.last_scan_at).toLowerCase()}
            </p>
            {p.error && <p className="provider__error">{p.error}</p>}
          </article>
        ))}
      </div>
      <p className="settings__lede">
        Steam y Epic Games tienen integración propia (instalados y biblioteca de la cuenta en «Biblioteca y cuentas»). Xbox, GOG, Battle.net, Ubisoft, EA, Riot, Rockstar, Amazon e itch.io todavía no: añádelos como juegos personalizados y marca su origen.
      </p>
      <h3 className="settings__sub">Juegos ocultos</h3>
      {hiddenGames.length === 0 ? (
        <p className="muted">No hay juegos ocultos.</p>
      ) : (
        <ul className="hidden-list">
          {hiddenGames.map((g) => (
            <li key={g.id} className="hidden-list__item">
              <Cover game={g} className="hidden-list__thumb" />
              <span className="hidden-list__name">{g.name}</span>
              <SourceBadge source={g.display_source} />
              <button className="btn btn--sm btn--glass" onClick={() => unhide(g)} {...focusable("button")}>
                <Eye size={15} /> Mostrar
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

// ---------------------------------------------------------------- Rendimiento

function Performance() {
  const prefs = usePrefs();
  return (
    <>
      <Row title="Animaciones" hint="Completas respeta la preferencia de movimiento reducido de Windows. Desactivadas quita todas las transiciones.">
        <Choice<Motion>
          label="Animaciones"
          value={prefs.motion}
          onChange={(v) => setPrefs({ motion: v })}
          options={[
            { v: "full", label: "Completas" },
            { v: "reduced", label: "Reducidas" },
            { v: "off", label: "Desactivadas" },
          ]}
        />
      </Row>
      <Row title="Fondo dinámico" hint="El arte del juego enfocado se proyecta en el fondo. Desactívalo en equipos lentos.">
        <Toggle label="Fondo dinámico" on={prefs.dynamicBackground} onChange={(v) => setPrefs({ dynamicBackground: v })} />
      </Row>
    </>
  );
}

// ---------------------------------------------------------------- Acerca de

function About() {
  const { agent, agentConnected } = useStore();
  return (
    <>
      <dl className="facts">
        <div>
          <dt>NOVA Agent</dt>
          <dd>{agentConnected ? "Conectado" : "Sin conexión"}</dd>
        </div>
        {agent && (
          <>
            <div>
              <dt>Versión</dt>
              <dd className="num">
                {agent.version}, protocolo {agent.protocol}
              </dd>
            </div>
            <div>
              <dt>Proceso</dt>
              <dd className="num">PID {agent.pid}</dd>
            </div>
            <div className="facts__wide">
              <dt>Datos</dt>
              <dd className="mono">{agent.data_dir}</dd>
            </div>
          </>
        )}
      </dl>
      <p className="settings__lede">
        Parte de Quick Resume se diseñó tras estudiar Scarlett (MIT, © 2026 Hussein Eltarras); el aviso completo está en THIRD_PARTY_NOTICES.md. Los sonidos de NOVA son originales y se generan con scripts/sound/make_nova_sounds.py.
      </p>
    </>
  );
}
