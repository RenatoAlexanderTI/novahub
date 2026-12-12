import { useEffect } from "react";

import { installNav } from "../nav";

/**
 * Navegación espacial de NOVA (teclado y mando). Toda la lógica vive en el controlador central
 * `nav/engine.ts`, compartido por la ventana principal y el Switcher.
 */
export function useSpatialNav() {
  useEffect(() => installNav(), []);
}

/** Modalidad de entrada (`data-input`): también la gestiona el controlador central. */
export function useInputModality() {
  useEffect(() => installNav(), []);
}
