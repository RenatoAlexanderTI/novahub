// Modo navegador (solo desarrollo): UI en http://localhost:1420 contra el agente real.
//
//   navegador → Vite :1420 → /rpc, /events, /art → nova-devbridge 127.0.0.1:5174 → named pipe → nova-agent
//
// 1. Compila nova-agent, nova-devbridge y nova-hub (el agente abre nova-hub con el atajo del Switcher;
//    en depuración carga la UI desde este mismo Vite).
// 2. Inicia nova-devbridge; este inicia nova-agent como proceso independiente si no está.
// 3. Comprueba /health y muestra el estado real (o el error real).
// 4. Inicia Vite.
// Ctrl+C cierra Vite y el puente. El agente sigue vivo y termina solo a los 30 s sin clientes.

import { spawn, spawnSync } from "node:child_process";
import { join } from "node:path";

import { EXE, ROOT, fail, run, shutdownAgent, sleep, targetDir } from "./lib.mjs";

const BRIDGE = "http://127.0.0.1:5174";

async function health() {
  try {
    const r = await fetch(`${BRIDGE}/health`, { signal: AbortSignal.timeout(12000) });
    return await r.json();
  } catch {
    return null;
  }
}

let existing = await health();
let bridge = null;
if (existing) {
  console.log("• nova-devbridge ya está escuchando en 127.0.0.1:5174; se reutiliza.");
} else {
  const state = await shutdownAgent();
  if (state === "closed") {
    console.log("• NOVA Agent en ejecución: cerrado para recompilarlo.");
    await sleep(800);
  } else if (state !== "absent") {
    fail(`Hay un NOVA Agent en ejecución y no se pudo cerrar: ${state}`);
  }
  // También la interfaz de escritorio: es la que el agente abre al pulsar el atajo del Switcher.
  // Una compilación antigua mostraría la ventana principal vieja en lugar del Switcher.
  if (process.platform === "win32") {
    const r = spawnSync("taskkill", ["/IM", `nova-hub${EXE}`, "/F"], { stdio: "ignore" });
    if (r.status === 0) console.log("• Interfaz de escritorio abierta: cerrada para recompilarla (las sesiones siguen en el agente).");
  }
  console.log("• Compilando nova-agent, nova-devbridge y nova-hub (interfaz del Switcher)…");
  if (run("cargo", ["build", "-p", "nova-agent", "-p", "nova-devbridge", "-p", "nova-hub"]) !== 0) fail("La compilación falló (ver arriba).");
  const exe = join(targetDir(), "debug", `nova-devbridge${EXE}`);
  bridge = spawn(exe, [], { cwd: ROOT, stdio: "inherit" });
  bridge.on("exit", (code) => {
    if (code !== null && code !== 0) console.error(`✖ nova-devbridge terminó con código ${code}.`);
  });
  for (let i = 0; i < 40 && !existing; i++) {
    await sleep(250);
    existing = await health();
  }
  if (!existing) fail("nova-devbridge no respondió en 127.0.0.1:5174 (ver mensajes arriba).");
}

if (existing.agent) {
  console.log(`✔ NOVA Agent PID ${existing.agent.pid} · protocolo ${existing.agent.protocol} · datos ${existing.agent.data_dir}`);
} else {
  console.error(`✖ El puente funciona pero NOVA Agent no: ${existing.error}`);
  console.error("  La UI mostrará este mismo error. Se inicia Vite igualmente para que puedas verlo.");
}

const ui = join(ROOT, "apps", "nova-ui");
const vite = spawn(process.execPath, [join(ui, "node_modules", "vite", "bin", "vite.js")], { cwd: ui, stdio: "inherit" });

const stop = () => {
  vite.kill();
  bridge?.kill();
  process.exit(0);
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
vite.on("exit", () => {
  bridge?.kill();
  process.exit(0);
});
