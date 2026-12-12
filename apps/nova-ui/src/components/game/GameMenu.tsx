import { Gamepad2, Info, Layers, Pause, Play, Star, X } from "lucide-react";

import { Menu, type MenuItem } from "../ui/Menu";
import { request } from "../../lib/transport";
import type { Game, Session } from "../../lib/types";
import { primaryOf, useGameActions } from "../../state/actions";
import { useStore } from "../../state/store";

/**
 * Opciones de un juego (X sobre una portada, o clic derecho). Solo acciones que el juego y su
 * sesión admiten de verdad en ese momento.
 */
export function GameMenu({ game, session, anchor, onClose }: { game: Game; session: Session | null; anchor: DOMRect; onClose: () => void }) {
  const { navigate, run } = useStore();
  const actions = useGameActions();
  const p = primaryOf(game, session);
  const can = (a: string) => session?.actions.includes(a as never) ?? false;
  const items: MenuItem[] = [];
  if (p.kind !== "busy") items.push({ id: "primary", label: p.label, icon: p.kind === "play" ? <Gamepad2 size={17} /> : <Play size={17} />, run: () => void actions.primary(game, session) });
  items.push({ id: "details", label: "Ver detalles", icon: <Info size={17} />, run: () => navigate({ name: "game", id: game.id }) });
  if (session && can("suspend")) items.push({ id: "suspend", label: "Suspender", icon: <Pause size={17} />, run: () => void actions.suspend(session) });
  if (session && can("close")) items.push({ id: "close", label: "Cerrar juego", icon: <X size={17} />, run: () => void actions.close(session) });
  if (session) items.push({ id: "qr", label: "Ver en Quick Resume", icon: <Layers size={17} />, run: () => navigate({ name: "quick-resume" }) });
  items.push({
    id: "fav",
    label: game.favorite ? "Quitar de favoritos" : "Añadir a favoritos",
    icon: <Star size={17} fill={game.favorite ? "currentColor" : "none"} />,
    run: () => void run(() => request<Game>({ method: "game_update", params: { id: game.id, patch: { favorite: !game.favorite } } })),
  });
  return <Menu title={game.name} anchor={{ x: anchor.left, y: anchor.bottom, rect: anchor }} items={items} onClose={onClose} />;
}
