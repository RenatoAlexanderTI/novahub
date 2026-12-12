// Compila nova-agent para que la UI (o nova-devbridge) pueda iniciarlo como proceso independiente.
//
//   node scripts/prepare-agent.mjs             → target/debug/nova-agent(.exe)
//   node scripts/prepare-agent.mjs --release   → target/release/nova-agent(.exe)
//                                                + src-tauri/binaries/nova-agent-<triple>(.exe) (sidecar del instalador)
//
// Si hay un agente en ejecución se le pide un cierre ordenado antes de compilar: Windows no
// permite reemplazar un .exe que se está ejecutando.

import { copyFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { EXE, ROOT, capture, fail, run, shutdownAgent, sleep, targetDir } from "./lib.mjs";

const release = process.argv.includes("--release");
const profile = release ? "release" : "debug";

const state = await shutdownAgent();
if (state === "closed") {
  console.log("• NOVA Agent en ejecución: cerrado de forma ordenada para recompilarlo.");
  await sleep(800); // Windows libera el ejecutable al terminar el proceso
} else if (state !== "absent") {
  fail(`Hay un NOVA Agent en ejecución y no se pudo cerrar: ${state}`);
}

console.log(`• Compilando nova-agent (${profile})…`);
const status = run("cargo", ["build", "-p", "nova-agent", ...(release ? ["--release"] : [])]);
if (status !== 0) {
  fail(
    "La compilación de nova-agent falló (ver arriba).\n" +
      "  Si el error es «Acceso denegado» (os error 5), otro proceso tiene abierto nova-agent.exe:\n" +
      "  Get-Process nova-agent | Stop-Process",
  );
}

const built = join(targetDir(), profile, `nova-agent${EXE}`);
if (!existsSync(built)) fail(`cargo terminó bien pero no existe ${built}`);
console.log(`✔ ${built}`);

if (release) {
  // Sidecar para el instalador (bundle.externalBin en tauri.bundle.conf.json).
  const triple = /host: (\S+)/.exec(capture("rustc", ["-vV"]))?.[1];
  if (!triple) fail("No se pudo leer el target de rustc (rustc -vV).");
  const dir = join(ROOT, "apps", "nova-ui", "src-tauri", "binaries");
  const dst = join(dir, `nova-agent-${triple}${EXE}`);
  mkdirSync(dir, { recursive: true });
  const same = existsSync(dst) && readFileSync(dst).equals(readFileSync(built));
  if (!same) copyFileSync(built, dst);
  console.log(`✔ sidecar ${dst}${same ? " (sin cambios)" : ""}`);
}
