---
version: 1
slug: "apps-nova-ui-src-app-tsx"
primary_target: "apps/nova-ui/src/App.tsx"
related_targets: ["apps/nova-ui/src/views/HomeView.tsx","apps/nova-ui/src/views/LibraryView.tsx","apps/nova-ui/src/views/GameDetailView.tsx","apps/nova-ui/src/views/SettingsView.tsx"]
---

Scope: NOVA HUB main window (Home, Biblioteca, Detalle de juego, Quick Resume, Ajustes) and the shell around them. Mode: experience on Home/Detalle (the game's art leads), operate on Biblioteca/Ajustes/Quick Resume (task, scanability). Audience: one PC gamer, couch or desk, controller in hand, often on a TV at night. Job: pick or resume a game in two presses; manage suspended sessions with honest numbers. Constraints: real agent data only, no invented sessions or art; every Quick Resume capability stays reachable; controller-complete; reduced motion; no Xbox copy.

## Direction contract

THESIS: NOVA is a planetarium at showtime — the dome is dark, the selected game is projected across it, and the focused thing flares like a new star. Refuses the category default of a tile dashboard (rows of rounded app tiles over a blurred wallpaper with a single brand-green ring).

OWN-WORLD: Deep-sky ground (blue-black #05070F → #0B1020), a faint celestial graticule (thin curved RA/Dec lines) as the structural horizon between hero and rows, star-atlas lettering (Archivo at its widest width, tracked small caps for catalog lines; Geist for reading). Starlight warm-white (#FFF1D6) fills the primary action and draws the focus ring; H-alpha rose (#FF5A7E) is NOVA's emission colour for active states and the flare mark; OIII teal for "ok", sodium amber for "warning". Surfaces are night-sky panes with a 1px starlight-tinted edge, never glass blur stacks.

STORY: The visitor sees the game they were last playing projected full-bleed, with its true state ("Suspendido · en memoria · hace 12 min") and one obvious primary action (Reanudar / Jugar). Below the horizon, Quick Resume sessions sit first, then Jump Back In, then live shortcuts. They press A and are back in the game; or LB/RB to Biblioteca, where large covers fill a star chart and the sky behind follows their focus.

FIRST VIEWPORT: Top bar (NOVA mark left, section tabs centered with LB/RB hints, clock + controller + memory dot right). Hero fills ~62% height: game art full-bleed, dark-to-sky gradient bottom-left; huge expanded title (clamp 56–120px) bottom-left at 6vw with the catalog line (source · state · time) set directly under it; actions row below that with the primary starlight pill holding focus. The graticule arc crosses at the hero's base; the Quick Resume row (2:3 covers ~200px) rides on it, its first card overlapping the hero edge.

FORM: planetarium / star atlas, candidate 7 of 7 on my ordered list (memory-card manager, cinema marquee, boxed-game shelf, arcade attract mode, split-flap board, game-magazine spread, planetarium). seed:773a428588c15194 (roll ran degraded: no challengers). Signature interaction: the "flare" — on focus, a four-point diffraction spike in H-alpha rose blooms at the card's corner (scale 0→1, 180 ms, transform only) while the starlight ring settles; the dome behind crossfades to that game's art. Motion grammar: exponential ease-out, nothing bounces, transform/opacity only, all switchable off.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
