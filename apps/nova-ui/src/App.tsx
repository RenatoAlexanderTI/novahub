import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { WifiOff } from "lucide-react";

import { Backdrop } from "./components/Backdrop";
import { SECTIONS, TopBar } from "./components/TopBar";
import { GameTransition } from "./components/GameTransition";
import { Toasts } from "./components/Toasts";
import { useGamepad } from "./hooks/useGamepad";
import { useInputModality, useSpatialNav } from "./hooks/useSpatialNav";
import { Button } from "./components/ui/Button";
import { Modal } from "./components/ui/Modal";
import { onPadPresence } from "./lib/pad";
import { FocusRing, cancelModal, focusFirst, navScope, page, recover } from "./nav";
import { play } from "./lib/sound";
import { shell, windowControls } from "./lib/transport";
import { useStore, type Route } from "./state/store";
import { useTransition } from "./state/transition";
import { GameDetailView } from "./views/GameDetailView";
import { GameFormDialog } from "./views/GameFormDialog";
import { HomeView } from "./views/HomeView";
import { LibraryView } from "./views/LibraryView";
import { QuickResumeView } from "./views/QuickResumeView";
import { SettingsView } from "./views/SettingsView";

function routeKey(r: Route) {
  return r.name === "game" ? `game:${r.id}` : r.name;
}

/**
 * Memoria del foco por pantalla: al volver (p. ej. del detalle a la Biblioteca) se recupera el
 * elemento que estaba seleccionado y la posición de desplazamiento. Nunca se queda sin foco: si
 * el elemento ya no existe, va al primero marcado como `data-autofocus` o al primero navegable.
 */
function useFocusMemory(route: Route, main: React.RefObject<HTMLElement | null>) {
  const memory = useRef(new Map<string, { key: string | null; scroll: number }>());
  const key = routeKey(route);
  const prev = useRef(key);

  // Guarda el foco de la pantalla que se deja (antes de que React la desmonte).
  if (prev.current !== key) {
    const active = document.activeElement as HTMLElement | null;
    memory.current.set(prev.current, { key: active?.closest("[data-focus-key]")?.getAttribute("data-focus-key") ?? null, scroll: main.current?.scrollTop ?? 0 });
    prev.current = key;
  }

  useLayoutEffect(() => {
    const saved = memory.current.get(key);
    const el = main.current;
    if (!el) return;
    el.scrollTop = saved?.scroll ?? 0;
    const pick = () => {
      const target =
        (saved?.key && el.querySelector<HTMLElement>(`[data-focus-key="${CSS.escape(saved.key)}"]`)) ||
        el.querySelector<HTMLElement>("[data-autofocus]:not([disabled])") ||
        el.querySelector<HTMLElement>("[data-nav]:not([disabled])");
      target?.focus({ preventScroll: !!saved });
      return !!target;
    };
    if (!pick()) {
      // La vista aún está cargando: se reintenta cuando aparezca contenido.
      const obs = new MutationObserver(() => pick() && obs.disconnect());
      obs.observe(el, { childList: true, subtree: true });
      const t = window.setTimeout(() => obs.disconnect(), 3000);
      return () => {
        obs.disconnect();
        window.clearTimeout(t);
      };
    }
  }, [key, main]);
}

export function App() {
  const { route, back, navigate, ambient, agentConnected, agentError, loaded, refresh, confirm, setConfirm, notify } = useStore();
  const [adding, setAdding] = useState(false);
  const openAdd = useCallback(() => setAdding(true), []);
  const closeAdd = useCallback(() => setAdding(false), []);
  const mainRef = useRef<HTMLElement>(null);

  const goBack = useCallback(() => {
    play("back");
    back();
  }, [back]);

  const transition = useTransition();
  // Al volver de un juego, la selección anterior sigue ahí (la ventana solo estaba minimizada);
  // si el foco se perdió, se recupera el elemento más cercano al último enfocado.
  useEffect(() => {
    if (transition.state.phase !== "returning") return;
    const id = requestAnimationFrame(() => {
      const a = document.activeElement;
      if (!a || a === document.body) recover() || focusFirst();
    });
    return () => cancelAnimationFrame(id);
  }, [transition.state.phase]);
  useSpatialNav();
  useInputModality();
  // Conectar o desconectar el mando se anuncia (dato real de la capa nativa de XInput).
  const pads = useRef<number | null>(null);
  useEffect(
    () =>
      onPadPresence((n) => {
        if (pads.current !== null && n !== pads.current) notify(n > pads.current ? "Mando conectado." : n === 0 ? "Mando desconectado. Puedes seguir con teclado o ratón." : "Un mando se desconectó.", "info");
        pads.current = n;
      }),
    [notify],
  );
  useGamepad(goBack);
  useFocusMemory(route, mainRef);

  // Escape vuelve atrás (los diálogos lo gestionan por su cuenta).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "F11") {
        e.preventDefault();
        void windowControls.toggleFullscreen();
        return;
      }
      // Escape: cierra el ámbito superior (modal, menú, selector, transición); si no hay, vuelve atrás.
      if (e.key === "Escape") {
        if (cancelModal()) {
          e.preventDefault();
          return;
        }
        const typing = (document.activeElement as HTMLElement | null)?.matches("input, textarea");
        if (!typing) goBack();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [goBack]);

  // LB/RB (y Ctrl+Tab / Ctrl+Mayús+Tab): sección anterior / siguiente. View: Inicio. Menu:
  // Switcher. LT/RT: una pantalla arriba / abajo.
  useEffect(() => {
    const current = route.name === "game" ? "library" : route.name;
    const step = (dir: number) => {
      if (navScope() !== document) return; // con un modal o menú abierto, LB/RB no cambian de sección
      const i = SECTIONS.findIndex((s) => s.route === current);
      const next = SECTIONS[(i + dir + SECTIONS.length) % SECTIONS.length];
      play("section");
      navigate({ name: next.route } as Route);
    };
    const onTab = (e: Event) => step((e as CustomEvent<number>).detail);
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.key === "Tab") {
        e.preventDefault();
        step(e.shiftKey ? -1 : 1);
      }
    };
    const onView = () => {
      if (current !== "home") {
        play("section");
        navigate({ name: "home" });
      }
    };
    // El Switcher suena al abrirse (su propia ventana): aquí no se repite el sonido.
    const onMenu = () => void shell.showSwitcher();
    // LT/RT: una pantalla, y el foco acompaña al contenido visible (nunca queda fuera de vista).
    const onPage = (e: Event) => {
      if (navScope() !== document) return;
      page(mainRef.current, (e as CustomEvent<number>).detail);
    };
    window.addEventListener("nova-tab", onTab);
    window.addEventListener("nova-view", onView);
    window.addEventListener("nova-menu", onMenu);
    window.addEventListener("nova-page", onPage);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("nova-tab", onTab);
      window.removeEventListener("nova-view", onView);
      window.removeEventListener("nova-menu", onMenu);
      window.removeEventListener("nova-page", onPage);
      window.removeEventListener("keydown", onKey);
    };
  }, [route.name, navigate]);

  // Al bajar, el contenido pasa por encima del arte: el fondo se atenúa para que el texto se lea.
  const dimBackdrop = (e: React.UIEvent<HTMLElement>) => {
    const el = e.currentTarget;
    el.parentElement?.toggleAttribute("data-scrolled", el.scrollTop > el.clientHeight * 0.22);
  };
  useEffect(() => {
    const el = mainRef.current;
    el?.parentElement?.toggleAttribute("data-scrolled", el.scrollTop > el.clientHeight * 0.22);
  }, [route]);

  const backdropMode = route.name === "home" ? "home" : route.name === "game" ? "detail" : route.name === "settings" ? "off" : "soft";

  return (
    <div className={`app${transition.state.phase === "returning" ? " app--returning" : ""}`} data-route={route.name}>
      <Backdrop game={ambient} mode={backdropMode} />
      <TopBar />
      <main className="main" ref={mainRef} key={routeKey(route)} onScroll={dimBackdrop}>
        {loaded && !agentConnected && (
          <div className="banner" role="alert">
            <WifiOff size={18} className="banner__icon" />
            <div className="banner__text">
              <strong>Sin conexión con NOVA Agent.</strong>
              <span className="banner__detail">{agentError ?? "Sin detalle del error."}</span>
            </div>
            <Button size="sm" onClick={() => refresh()} focusKey="banner:retry">
              Reintentar
            </Button>
          </div>
        )}
        {route.name === "home" && <HomeView onAdd={openAdd} />}
        {route.name === "library" && <LibraryView onAdd={openAdd} />}
        {route.name === "game" && <GameDetailView id={route.id} />}
        {route.name === "quick-resume" && <QuickResumeView />}
        {route.name === "settings" && <SettingsView section={route.section} />}
      </main>
      <GameTransition />
      {adding && <GameFormDialog onClose={closeAdd} />}
      {confirm && (
        <Modal
          title={confirm.title}
          tone={confirm.danger ? "danger" : undefined}
          onClose={() => {
            play("menu-close");
            setConfirm(null);
          }}
          footer={
            <>
              <Button
                autoFocus
                focusKey="confirm:cancel"
                onClick={() => {
                  play("menu-close");
                  setConfirm(null);
                }}
              >
                Cancelar
              </Button>
              <Button
                variant={confirm.danger ? "danger" : "star"}
                focusKey="confirm:accept"
                onClick={() => {
                  const c = confirm;
                  setConfirm(null);
                  c.run().catch((e) => notify(e instanceof Error ? e.message : String(e), "error"));
                }}
              >
                {confirm.accept}
              </Button>
            </>
          }
        >
          <p className="prose prose--lines">{confirm.body}</p>
        </Modal>
      )}
      <Toasts />
      <FocusRing />
    </div>
  );
}
