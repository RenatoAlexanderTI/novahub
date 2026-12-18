// Prueba de extremo a extremo de la interfaz en modo navegador contra el agente REAL.
//
//   1. En otra terminal: `npm run dev:browser` (desde apps/nova-ui). Arranca nova-devbridge, que
//      inicia nova-agent, y Vite en http://localhost:1420.
//   2. `node scripts/e2e-browser.mjs [carpeta-de-capturas]`
//      (con Playwright global: `NODE_PATH="$(npm root -g)" node scripts/e2e-browser.mjs`)
//
// Usa Playwright (no es dependencia del proyecto: se resuelve el instalado en el sistema o con
// `npm i -g playwright`). No simula respuestas: si el agente falla, la prueba falla.
// En Linux, volumen e inicio con Windows responden UNSUPPORTED y la prueba comprueba que la UI
// lo muestra tal cual; en Windows comprueba que el OSD muestra el volumen real.

import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

const require = createRequire(import.meta.url);
let chromium;
try {
  ({ chromium } = require("playwright"));
} catch {
  console.error("✖ Falta Playwright: instálalo con «npm i -g playwright» y «npx playwright install chromium».");
  process.exit(2);
}

const UI = process.env.NOVA_UI_URL ?? "http://localhost:1420";
const OUT = process.argv[2] ?? join(tmpdir(), "nova-e2e");
mkdirSync(OUT, { recursive: true });

const rpc = async (body) => {
  const r = await fetch(`${UI}/rpc`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  return r.json();
};

const results = [];
const check = (name, ok, detail = "") => {
  results.push({ name, ok });
  console.log(`${ok ? "✔" : "✖"} ${name}${detail ? ` — ${detail}` : ""}`);
};

const info = await rpc({ method: "agent_info" }).catch((e) => ({ error: { message: String(e) } }));
if (!info.ok) {
  console.error(`✖ El agente no responde a través de ${UI}/rpc: ${info.error?.message ?? "sin respuesta"}. ¿Está «npm run dev:browser» en marcha?`);
  process.exit(2);
}
const windows = info.ok.platform === "windows";
check("Protocolo IPC v2", info.ok.protocol === 2, `agente ${info.ok.version} en ${info.ok.platform}`);

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
const pageErrors = [];
page.on("pageerror", (e) => pageErrors.push(e.message));

// ── Ajustes → Energía y continuidad ───────────────────────────────────────
await page.goto(UI);
await page.getByRole("button", { name: "Ajustes" }).first().click();
await page.getByRole("button", { name: "Energía y continuidad" }).click();
await page.getByText("Qué sobrevive a qué").waitFor({ timeout: 8000 });
check("Tabla de niveles visible", await page.getByText("QR1 · En memoria").isVisible());
check("QRP se declara no disponible", await page.getByText(/No disponible para juegos nativos/).isVisible());
check("Diario de energía con el arranque del agente", await page.getByText("NOVA Agent iniciado").first().isVisible());
if (windows) {
  check("Hibernar disponible o con motivo", await page.getByText("Hibernar el equipo").isVisible());
} else {
  check("Hibernar: no disponible y con motivo (sin Windows)", await page.getByText("Solo disponible en Windows con NOVA Agent.").isVisible());
}
await page.screenshot({ path: join(OUT, "settings-power.png") });

// ── Ajustes → Quick Resume → Perfil de recursos ───────────────────────────
await page.getByRole("button", { name: "Quick Resume" }).last().click();
await page.getByText("Perfil de recursos").first().waitFor();
await page.getByRole("radio", { name: "Rendimiento" }).click();
await page.waitForTimeout(400);
const st = await rpc({ method: "quick_resume_state" });
check("Perfil de recursos guardado en el agente", st.ok?.policy?.profile === "PERFORMANCE", `policy.profile = ${st.ok?.policy?.profile}`);
await page.getByRole("radio", { name: "Equilibrado" }).click();
await page.screenshot({ path: join(OUT, "settings-qr-profile.png") });

// ── Ajustes → General → Iniciar con Windows ───────────────────────────────
await page.getByRole("button", { name: "General" }).click();
await page.getByText("Iniciar con Windows").waitFor();
if (windows) {
  check("Selector de inicio con Windows", await page.getByRole("radio", { name: "Solo agente" }).isVisible());
} else {
  check("Inicio con Windows: UNSUPPORTED mostrado tal cual", await page.getByText(/solo está disponible en Windows/).first().isVisible());
}

// ── Ficha del juego: modo de foco y overlay («Activación controlada») ─────────
// Un juego propio temporal (acceso por protocolo: no se abre en esta prueba) que se borra al final.
const added = await rpc({ method: "custom_add", params: { input: { name: "NOVA E2E Ventanas", target: "steam://rungameid/480" } } });
const gameId = added.ok?.id ?? added.ok?.game?.id;
check("Juego temporal añadido", Boolean(gameId), added.error?.message ?? "");
if (gameId) {
  await page.getByRole("button", { name: "Biblioteca" }).first().click();
  await page.getByText("NOVA E2E Ventanas").first().click();
  const toggle = page.getByRole("switch", { name: "Activación controlada" });
  await toggle.waitFor({ timeout: 6000 });
  check("Activación controlada: desactivada por defecto", (await toggle.getAttribute("aria-checked")) === "false");
  await toggle.click();
  await page.waitForTimeout(400);
  const on = await rpc({ method: "qr_game_compat", params: { game_id: gameId } });
  check("Activación controlada guardada en el agente", on.ok?.window_mode === "CONTROLLED", `window_mode = ${on.ok?.window_mode}`);
  check("El interruptor refleja el modo guardado", (await toggle.getAttribute("aria-checked")) === "true");
  await toggle.scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(OUT, "game-window-mode.png") });
  await toggle.click();
  await page.waitForTimeout(400);
  const off = await rpc({ method: "qr_game_compat", params: { game_id: gameId } });
  check("Volver a Estándar", off.ok?.window_mode === "STANDARD", `window_mode = ${off.ok?.window_mode}`);
  await rpc({ method: "game_remove", params: { id: gameId } });
}

// ── Switcher: volumen con − / + ───────────────────────────────────────────
const sw = await browser.newPage({ viewport: { width: 1600, height: 900 } });
sw.on("pageerror", (e) => pageErrors.push(e.message));
await sw.goto(`${UI}/?view=switcher`);
await sw.waitForTimeout(1500);
await sw.keyboard.press("+");
const osd = sw.locator(".sw-osd");
await osd.waitFor({ timeout: 4000 });
const osdText = (await osd.textContent()) ?? "";
if (windows) {
  check("OSD de volumen con el valor real", /\d+|Silencio/.test(osdText), osdText.trim());
} else {
  check("OSD muestra que el volumen no está disponible", /solo está disponible en Windows/.test(osdText), osdText.trim());
}
await sw.screenshot({ path: join(OUT, "switcher-volume.png") });

check("Sin errores de JavaScript en la página", pageErrors.length === 0, pageErrors.join(" | "));
await browser.close();

const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed}/${results.length} comprobaciones correctas. Capturas en ${OUT}`);
process.exit(failed ? 1 : 0);
