// Utilidades compartidas por los scripts de desarrollo de NOVA (Node, sin dependencias).
import { spawnSync } from "node:child_process";
import net from "node:net";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
export const IS_WIN = process.platform === "win32";
export const EXE = IS_WIN ? ".exe" : "";

export function fail(msg) {
  console.error(`\n✖ ${msg}\n`);
  process.exit(1);
}

export function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { cwd: ROOT, stdio: "inherit", shell: false, ...opts });
  if (r.error) fail(`No se pudo ejecutar ${cmd}: ${r.error.message}`);
  return r.status ?? 1;
}

export function capture(cmd, args) {
  const r = spawnSync(cmd, args, { cwd: ROOT, encoding: "utf8" });
  if (r.error || r.status !== 0) fail(`${cmd} ${args.join(" ")} falló: ${r.error?.message ?? r.stderr}`);
  return r.stdout;
}

/** Carpeta `target` real del workspace (respeta CARGO_TARGET_DIR). */
export function targetDir() {
  return JSON.parse(capture("cargo", ["metadata", "--format-version", "1", "--no-deps"])).target_directory;
}

/** Nombre del canal local del agente (mismo que nova-ipc: `nova-agent-v1`). */
const PIPE = IS_WIN ? "\\\\.\\pipe\\nova-agent-v1" : "\0nova-agent-v1";

/** Pide al agente un cierre ordenado. Devuelve "closed", "absent" o un mensaje de rechazo. */
export function shutdownAgent(timeoutMs = 3000) {
  return new Promise((done) => {
    const sock = net.connect(PIPE);
    const timer = setTimeout(() => {
      sock.destroy();
      done("sin respuesta del agente");
    }, timeoutMs);
    let buf = "";
    sock.on("connect", () => {
      sock.write(JSON.stringify({ type: "request", id: 1, request: { method: "agent_shutdown" } }) + "\n");
    });
    sock.on("data", (d) => {
      buf += d;
      if (!buf.includes("\n")) return;
      clearTimeout(timer);
      sock.destroy();
      try {
        const msg = JSON.parse(buf.split("\n")[0]);
        done(msg.error ? msg.error.message : "closed");
      } catch {
        done("respuesta inválida del agente");
      }
    });
    sock.on("error", () => {
      clearTimeout(timer);
      done("absent");
    });
  });
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
