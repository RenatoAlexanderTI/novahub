---
version: 1
slug: "apps-nova-ui-src-app-tsx"
primary_target: "apps/nova-ui/src/App.tsx"
related_targets: ["apps/nova-ui/src/views/HomeView.tsx","apps/nova-ui/src/views/LibraryView.tsx","apps/nova-ui/src/views/GameDetailView.tsx","apps/nova-ui/src/views/SettingsView.tsx"]
---

Scope: NOVA HUB main window (Home, Biblioteca, Detalle de juego, Quick Resume, Ajustes) and the shell around them. Mode: experience on Home/Detalle (the game's art leads), operate on Biblioteca/Ajustes/Quick Resume (task, scanability). Audience: one PC gamer, couch or desk, controller in hand, often on a TV at night. Job: pick or resume a game in two presses; manage suspended sessions with honest numbers. Constraints: real agent data only, no invented sessions or art; every Quick Resume capability stays reachable; controller-complete; reduced motion; no Xbox copy.

## Direction contract

THESIS: The game's art owns the first screen; NOVA is the light around it. The brief asked for a console dashboard inspired by current consoles, with NOVA's own identity: no vendor logos, sounds or one-to-one layout.

OWN-WORLD: Neutral graphite tinted 7 to 14 % by the selected art, white for the primary action and focus, aurora green for "on". Blue means memory, violet means disk, always with icon and words. See DESIGN.md.

FIRST VIEWPORT: Left-aligned top bar, full-bleed art, the game's logo or name, its true state and one white action. Directly under it, the main row of square tiles; the start of Quick Resume is visible at 1080p.

FORM: console dashboard. Signature interaction: the focused tile opens from square to 16:9 while the backdrop crossfades. Strong ease-out, nothing bounces, everything can be switched off.

This replaces the planetarium direction (2026-12-03).
