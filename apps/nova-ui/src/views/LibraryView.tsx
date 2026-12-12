import { useEffect, useMemo, useRef, useState } from "react";
import { Clock, Download, Library, LayoutGrid, Layers, Plus, RefreshCw, Search, Star, X } from "lucide-react";

import { GameCard } from "../components/game/GameCard";
import { LibraryPanel } from "../components/game/LibraryPanel";
import { GameGrid } from "../components/game/GameCarousel";
import { Button } from "../components/ui/Button";
import { EmptyState, LoadingState } from "../components/ui/EmptyState";
import { PadGlyph } from "../components/ui/PadGlyph";
import { Select } from "../components/ui/Select";
import { NavZone, focusable } from "../nav";
import { SOURCE_META, onThisPc } from "../lib/format";
import { play } from "../lib/sound";
import type { AccountStatus, Game, SourceKind } from "../lib/types";
import { sessionOf, useGameActions } from "../state/actions";
import { useStore } from "../state/store";

type Category = "all" | "installed" | "owned" | "recent" | "quick-resume" | "favorites";
type Sort = "name" | "recent" | "added" | "size";
type ProviderFilter = "all" | SourceKind;
type StateFilter = "all" | "installed" | "not-installed";

const SORT_LABEL: Record<Sort, string> = { name: "Nombre", recent: "Última ejecución", added: "Fecha de incorporación", size: "Tamaño" };
const STATE_LABEL: Record<StateFilter, string> = { all: "Todos los estados", installed: "Instalados", "not-installed": "No instalados" };
const ACCOUNT_STATE_LABEL: Record<AccountStatus["state"], string> = {
  NOT_CONFIGURED: "Cuenta sin conectar",
  SYNCING: "Sincronizando",
  SYNCED: "Sincronizado",
  DISCONNECTED: "Cuenta desconectada",
  AUTH_ERROR: "Error de autenticación",
  PRIVATE: "Biblioteca privada",
  PARTIAL: "Datos parcialmente disponibles",
  ERROR: "Error de sincronización",
  CLIENT_MISSING: "Launcher no instalado",
};
const ACCOUNT_NAME: Partial<Record<SourceKind, string>> = { STEAM: "Steam", EPIC: "Epic Games", CUSTOM: "Juegos personalizados", XBOX: "Xbox / Microsoft Store", BATTLE_NET: "Battle.net", AMAZON: "Amazon Games", ITCH: "itch.io" };
const CAT_ICON: Partial<Record<Category, React.ReactNode>> = {
  all: <LayoutGrid size={18} />,
  installed: <Download size={18} />,
  owned: <Library size={18} />,
  recent: <Clock size={18} />,
  "quick-resume": <Layers size={18} />,
  favorites: <Star size={18} />,
};

/** Último juego seleccionado: al volver de su ficha, el panel lo muestra de nuevo. */
let lastFocusedId: string | null = null;

function stored<T extends string>(key: string, initial: T): [T, (v: T) => void] {
  let v = initial;
  try {
    v = (localStorage.getItem(`nova.${key}`) as T) ?? initial;
  } catch {
    /* sin almacenamiento */
  }
  return [
    v,
    (n: T) => {
      try {
        localStorage.setItem(`nova.${key}`, n);
      } catch {
        /* sin almacenamiento */
      }
    },
  ];
}

export function LibraryView({ onAdd }: { onAdd: () => void }) {
  const { games, loaded, scanning, syncLibrary, navigate, setAmbient, qr, accounts } = useStore();
  const sessions = qr?.sessions ?? [];
  const [savedCat, saveCat] = stored<Category>("library.category", "all");
  const [savedSort, saveSort] = stored<Sort>("library.sort", "name");
  const [savedProv, saveProv] = stored<ProviderFilter>("library.provider", "all");
  const [savedState, saveState] = stored<StateFilter>("library.state", "all");
  const [cat, setCatState] = useState<Category>(Object.keys(CAT_ICON).includes(savedCat) ? savedCat : "all");
  const [sort, setSortState] = useState<Sort>(savedSort in SORT_LABEL ? savedSort : "name");
  const [prov, setProvState] = useState<ProviderFilter>(savedProv);
  const [stateF, setStateFState] = useState<StateFilter>(savedState in STATE_LABEL ? savedState : "all");
  const [query, setQuery] = useState("");
  const [focused, setFocused] = useState<Game | null>(() => games.find((g) => g.id === lastFocusedId) ?? null);
  const searchRef = useRef<HTMLInputElement>(null);
  const actions = useGameActions();

  // Y del mando: acción principal del juego enfocado (Jugar / Reanudar / Ir al juego).
  useEffect(() => {
    const onSecondary = () => {
      const g = focused && games.find((x) => x.id === focused.id);
      if (g && document.activeElement?.getAttribute("data-focus-key") === `lib:${g.id}`) void actions.primary(g, sessionOf(sessions, g.id));
    };
    window.addEventListener("nova-secondary", onSecondary);
    return () => window.removeEventListener("nova-secondary", onSecondary);
  }, [focused, games, sessions, actions]);

  const setCat = (c: Category) => {
    if (c !== cat) play("tab");
    setCatState(c);
    saveCat(c);
  };
  const setSort = (s: Sort) => {
    setSortState(s);
    saveSort(s);
  };
  const setProv = (p: ProviderFilter) => {
    setProvState(p);
    saveProv(p);
  };
  const setStateF = (v: StateFilter) => {
    setStateFState(v);
    saveState(v);
  };

  // Ctrl+F o «/» enfocan la búsqueda; X del mando fuera de una portada también.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = (document.activeElement as HTMLElement | null)?.matches("input, textarea");
      if ((e.ctrlKey && e.key.toLowerCase() === "f") || (e.key === "/" && !typing)) {
        e.preventDefault();
        searchRef.current?.focus();
      }
    };
    const onContext = () => searchRef.current?.focus();
    window.addEventListener("keydown", onKey);
    window.addEventListener("nova-context", onContext);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("nova-context", onContext);
    };
  }, []);

  const qrGames = useMemo(() => new Set(sessions.filter((s) => s.state !== "ENDED").map((s) => s.game_id)), [sessions]);
  // Nombre en minúsculas precalculado: la búsqueda recorre toda la biblioteca (cientos o miles).
  const keyed = useMemo(() => games.map((g) => ({ g, key: g.name.toLowerCase() })), [games]);
  const providerOk = (g: Game) => prov === "all" || g.display_source === prov;
  const stateOk = (g: Game) => stateF === "all" || (stateF === "installed" ? onThisPc(g) : !onThisPc(g));
  const categories = useMemo(() => {
    const count = (f: (g: Game) => boolean) => games.filter(f).length;
    const list: { id: Category; label: string; n: number }[] = [
      { id: "all", label: "Todos los juegos", n: games.length },
      { id: "installed", label: "Instalados", n: count(onThisPc) },
      { id: "owned", label: "Mi biblioteca", n: count((g) => g.install_state === "NOT_INSTALLED") },
      { id: "recent", label: "Jugados recientemente", n: count((g) => !!g.last_played_at) },
      { id: "quick-resume", label: "Quick Resume", n: count((g) => qrGames.has(g.id)) },
      { id: "favorites", label: "Favoritos", n: count((g) => g.favorite) },
    ];
    // Solo plataformas con juegos: NOVA no inventa integraciones ni filtros vacíos.
    const sources = (Object.keys(SOURCE_META) as SourceKind[]).filter((s) => games.some((g) => g.display_source === s));
    return { list, sources };
  }, [games, qrGames]);

  const sorter = useMemo(() => {
    const byName = (a: Game, b: Game) => a.name.localeCompare(b.name, "es");
    return (a: Game, b: Game) => {
      if (sort === "recent" || cat === "recent") return (b.last_played_at ?? 0) - (a.last_played_at ?? 0) || byName(a, b);
      if (sort === "added") return (b.added_at ?? 0) - (a.added_at ?? 0) || byName(a, b);
      if (sort === "size") return (b.size_on_disk ?? -1) - (a.size_on_disk ?? -1) || byName(a, b);
      return byName(a, b);
    };
  }, [sort, cat]);

  // Grupos que se muestran: en «Todos» (y al buscar), primero lo instalado y después «Mi
  // biblioteca»; un juego nunca aparece en dos grupos.
  const groups = useMemo(() => {
    const q = query.trim().toLowerCase();
    const searching = q.length > 0;
    const base = keyed.filter(({ g, key }) => providerOk(g) && stateOk(g) && (!searching || key.includes(q))).map((x) => x.g);
    const inCat = (g: Game) => {
      if (searching) return true; // la búsqueda consulta toda la biblioteca
      switch (cat) {
        case "installed":
          return onThisPc(g);
        case "owned":
          return g.install_state === "NOT_INSTALLED";
        case "recent":
          return !!g.last_played_at;
        case "quick-resume":
          return qrGames.has(g.id);
        case "favorites":
          return g.favorite;
        default:
          return true;
      }
    };
    const list = base.filter(inCat).sort(sorter);
    if (cat !== "all" && !searching) return [{ id: cat, title: null as string | null, games: list }];
    const installed = list.filter(onThisPc);
    const owned = list.filter((g) => g.install_state === "NOT_INSTALLED");
    const gone = list.filter((g) => !onThisPc(g) && g.install_state !== "NOT_INSTALLED");
    return [
      { id: "installed", title: "Instalados", games: installed },
      { id: "owned", title: "Mi biblioteca", games: owned },
      { id: "unavailable", title: "No disponibles", games: gone },
    ].filter((x) => x.games.length > 0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keyed, query, cat, sorter, qrGames, prov, stateF]);
  const shownCount = groups.reduce((n, x) => n + x.games.length, 0);

  if (!loaded)
    return (
      <div className="page library">
        <LoadingState count={8} />
      </div>
    );

  const catLabel = query.trim() ? "Resultados en toda la biblioteca" : categories.list.find((c) => c.id === cat)?.label ?? "Todos los juegos";
  const accountChips = (accounts?.accounts ?? []).filter((a) => games.some((g) => g.source === a.source) || a.state !== "CLIENT_MISSING");
  // Juego del panel: el seleccionado (con sus datos al día) si sigue a la vista; si no, el
  // primero de la lista. El panel nunca mueve el foco: solo refleja la selección.
  const visible = groups.flatMap((x) => x.games);
  const shown = (focused && visible.find((g) => g.id === focused.id)) || visible[0] || null;
  const shownSession = shown ? sessionOf(sessions, shown.id) : null;

  const catButton = (c: { id: Category; label: string; n: number }) => (
    <button
      key={c.id}
      type="button"
      className="pivot"
      aria-pressed={cat === c.id && !query.trim()}
      onClick={() => setCat(c.id)}
      {...focusable("item", `cat:${c.id}`)}
    >
      <span className="pivot__icon" aria-hidden>
        {CAT_ICON[c.id]}
      </span>
      <span className="pivot__label">{c.label}</span>
      <span className="pivot__n num">{c.n}</span>
    </button>
  );

  return (
    <div className="page library">
      <section className="library__main" aria-label={catLabel}>
        <NavZone id="library-bar" axis="x" as="header" className="library__bar">
          <h1 className="library__title">Biblioteca</h1>
          <div className="search">
            <Search size={18} className="search__icon" aria-hidden />
            <input
              ref={searchRef}
              type="search"
              placeholder="Buscar en la biblioteca"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && query) {
                  e.stopPropagation();
                  setQuery("");
                }
              }}
              aria-label="Buscar juegos"
              {...focusable("field", "lib:search", { ring: "^.search" })}
            />
            {query ? (
              <button type="button" className="search__clear" aria-label="Borrar búsqueda" onClick={() => setQuery("")} {...focusable("button", "lib:search-clear")}>
                <X size={16} />
              </button>
            ) : (
              <span className="search__hint only-pad" aria-hidden>
                <PadGlyph b="X" size="sm" />
              </span>
            )}
          </div>
          <span className="library__tools">
            <Button size="sm" variant="quiet" icon={<Plus size={17} />} onClick={onAdd} focusKey="lib:add">
              Añadir juego
            </Button>
            <Button size="sm" variant="quiet" icon={<RefreshCw size={16} className={scanning ? "spin" : ""} />} onClick={() => syncLibrary(true)} disabled={scanning} focusKey="lib:scan">
              {scanning ? "Actualizando…" : "Actualizar"}
            </Button>
          </span>
        </NavZone>

        <NavZone id="library-cats" axis="x" as="nav" className="pivots" aria-label="Categorías">
          {categories.list.map(catButton)}
        </NavZone>

        <div className="library__filters">
          <NavZone id="library-filters" axis="x" className="library__selects">
            <Select<ProviderFilter>
              label="Proveedor"
              value={prov}
              onChange={setProv}
              options={[{ v: "all" as ProviderFilter, label: "Todos los proveedores" }, ...categories.sources.map((s) => ({ v: s as ProviderFilter, label: ACCOUNT_NAME[s] ?? SOURCE_META[s].label }))]}
              focusKey="lib:provider"
            />
            <Select<StateFilter> label="Estado" value={stateF} onChange={setStateF} options={(Object.keys(STATE_LABEL) as StateFilter[]).map((v) => ({ v, label: STATE_LABEL[v] }))} focusKey="lib:state" />
            <Select<Sort> label="Ordenar" value={sort} onChange={setSort} options={(Object.keys(SORT_LABEL) as Sort[]).map((s) => ({ v: s, label: SORT_LABEL[s] }))} focusKey="lib:sort" />
          </NavZone>
          {accountChips.length > 0 && (
            <NavZone id="library-sync" axis="x" className="libsync" aria-live="polite">
              {accountChips.map((a) => (
                <button
                  key={a.source}
                  type="button"
                  className="libsync__chip"
                  data-state={a.state}
                  title={[a.detail, a.family?.detail].filter(Boolean).join(" ")}
                  onClick={() => navigate({ name: "settings", section: "library" })}
                  {...focusable("item", `libsync:${a.source}`)}
                >
                  <span className="libsync__dot" aria-hidden />
                  <strong>{ACCOUNT_NAME[a.source] ?? a.source}</strong>
                  <span>
                    {a.state === "SYNCED" && a.count != null ? `${a.count} en la cuenta` : ACCOUNT_STATE_LABEL[a.state]}
                    {a.state === "SYNCED" && !a.verified ? " (caché del launcher)" : ""}
                    {a.family?.state === "SYNCED" && a.family.count ? ` · ${a.family.count} de la familia` : ""}
                  </span>
                  {a.state !== "SYNCED" && a.detail && <span className="libsync__detail">{a.detail}</span>}
                </button>
              ))}
            </NavZone>
          )}

        </div>

        {query.trim() && (
          <h2 className="library__cat">
            {catLabel} <span className="num">{shownCount}</span>
          </h2>
        )}

        {shownCount === 0 ? (
          <EmptyState
            title={query ? `Nada coincide con «${query}»` : "Categoría vacía"}
            actions={
              query ? (
                <NavZone id="lib-empty" axis="x" className="empty__actions">
                  <Button size="sm" onClick={() => setQuery("")} focusKey="lib:clear-empty" autoFocus>
                    Borrar búsqueda
                  </Button>
                </NavZone>
              ) : undefined
            }
          >
            {query
              ? "Prueba con otra parte del nombre o quita los filtros de proveedor y estado."
              : cat === "favorites"
                ? "Marca un juego como favorito con X sobre su portada (o desde su ficha)."
                : cat === "owned"
                  ? "Aquí aparecen los juegos de tus cuentas que no están instalados. Conecta Steam o Epic en Ajustes → Biblioteca."
                  : "No hay juegos con estos filtros."}
          </EmptyState>
        ) : (
          groups.map((grp, gi) => (
            <div key={grp.id} className="library__group">
              {grp.title && (
                <h3 className="library__section-title">
                  {grp.title} <span className="num">{grp.games.length}</span>
                </h3>
              )}
              <GameGrid id={`library-grid-${grp.id}`} label={grp.title ?? catLabel}>
                {grp.games.map((g, i) => {
                  const s = sessionOf(sessions, g.id);
                  return (
                    <div role="listitem" key={g.id} className="ggrid__cell">
                      <GameCard
                        game={g}
                        session={s}
                        name={g.name}
                        platform
                        focusKey={`lib:${g.id}`}
                        // Foco inicial: la primera portada (nunca el panel ni la barra).
                        autoFocus={gi === 0 && i === 0}
                        onFocus={() => {
                          lastFocusedId = g.id;
                          setFocused(g);
                          setAmbient(g);
                        }}
                        onActivate={() => {
                          play("select");
                          navigate({ name: "game", id: g.id });
                        }}
                      />
                    </div>
                  );
                })}
              </GameGrid>
            </div>
          ))
        )}
      </section>

      <LibraryPanel game={shown} session={shownSession} />
    </div>
  );
}
