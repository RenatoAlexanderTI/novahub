import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// En el navegador (solo desarrollo) la UI habla con NOVA Agent a través de nova-devbridge.
const bridge = process.env.NOVA_DEVBRIDGE ?? "http://127.0.0.1:5174";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    proxy: {
      "/rpc": bridge,
      "/events": bridge,
      "/art": bridge,
    },
  },
  build: { target: "chrome120", sourcemap: false },
});
