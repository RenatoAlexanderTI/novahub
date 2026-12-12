// Pide a NOVA Agent un cierre ordenado. Imprime: closed | absent | <motivo del rechazo>.
import { shutdownAgent } from "./lib.mjs";

const r = await shutdownAgent();
console.log(r);
process.exit(r === "closed" || r === "absent" ? 0 : 1);
