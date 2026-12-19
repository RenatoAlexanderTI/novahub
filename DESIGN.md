---
name: NOVA HUB
description: The game's own art fills the room; NOVA is the light around it. Neutral graphite that takes a trace of each game's colour, white for the one action and the focus, aurora green for what is on.
colors:
  sky-0: "#0b0d0e"
  sky-1: "#121516"
  sky-2: "#1a1e1f"
  sky-3: "#24292a"
  sky-4: "#333a3b"
  edge: "rgba(226, 238, 232, 0.09)"
  edge-strong: "rgba(226, 238, 232, 0.19)"
  text: "#f4f7f6"
  text-2: "#bcc5c1"
  text-3: "#97a19d"
  starlight: "#ffffff"
  starlight-ink: "#0d1112"
  nova: "#74dd95"
  nova-ink: "#04210f"
  ok: "#74dd95"
  mem: "#8cc8ff"
  disk: "#c5a9ff"
  warn: "#ffc163"
  bad: "#ff8577"
typography:
  display:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "72u"
    fontWeight: 780
    lineHeight: 1
    letterSpacing: "-0.02em"
    fontVariation: "\"wdth\" 104"
  headline:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "38u"
    fontWeight: 760
  title:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "27u"
    fontWeight: 720
  body:
    fontFamily: "Geist Variable, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "16u"
    lineHeight: 1.5
  small:
    fontFamily: "Geist Variable, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "14.5u"
rounded:
  xs: "4u"
  sm: "8u"
  md: "8u"
  lg: "12u"
  pill: "999px"
spacing:
  page-x: "max(64u, 3.4vw)"
  tile: "226u"
  tile-open: "402u"
components:
  button-star:
    backgroundColor: "{colors.starlight}"
    textColor: "{colors.starlight-ink}"
    rounded: "{rounded.sm}"
  button-default:
    backgroundColor: "rgba(9, 11, 12, 0.5)"
    textColor: "{colors.text}"
    rounded: "{rounded.sm}"
  button-danger:
    backgroundColor: "rgba(255, 133, 119, 0.14)"
    textColor: "#ffc9c1"
    rounded: "{rounded.sm}"
  tab-active:
    backgroundColor: "rgba(226, 238, 232, 0.1)"
    textColor: "{colors.text}"
    rounded: "{rounded.sm}"
  panel:
    backgroundColor: "rgba(25, 29, 30, 0.9)"
    rounded: "{rounded.lg}"
---

# Design System: NOVA HUB 4.0, «Aurora»

`u` is the console unit: 1px at 1080 lines, 1.33px at 1440p, 2px at 4K. Every size uses it, so the
interface looks the same from the couch on any screen.

## Overview

**Creative North Star: "The light around the game"**

NOVA is used at night, on a large screen, with a controller or a keyboard. The player came for a game,
so the game's own art owns the first screen and NOVA steps back. What NOVA contributes is certainty:
which game is running, which is paused, and whether that pause lives in memory or on disk.

The structure is a console dashboard: one large hero, one main row directly under it, quieter rows
below. The language is NOVA's own, not a vendor's: no vendor logos, shapes, sounds or names.

**Key Characteristics:**
- Full-bleed art of the selected game. With only a vertical cover it is blurred, never stretched.
- Neutral graphite surfaces carrying 7 to 14 % of a colour sampled from that art.
- Square tiles; the focused one opens to 16:9 and reveals the wide art. This is the signature.
- White for the primary action and the focus ring. Green only for "on" and "playing".
- Blue for memory, violet for disk. Always with an icon and words.

## Colors

### Named Rules
**The One White Rule.** One white-filled button per screen: what the player most likely wants.

**The Two Homes Rule.** A paused game is either in memory (`mem`, RAM icon, "En memoria") or on disk
(`disk`, drive icon, "Guardado en disco"). A memory session is never called saved. A running game says
where it *will* go: "Quedará en memoria".

**The Borrowed Colour Rule.** `--tint` comes from the art and only touches surfaces. It never colours
text, states or focus, so contrast does not depend on the game.

**The State Rule.** Green, blue, violet, amber and red each mean something. Without a state behind it,
a colour is a defect.

## Typography

Archivo (slightly wide) for names and titles; Geist for reading; Cascadia Mono only for paths and
literal commands. Sentence case everywhere. No tracked capitals, no eyebrow labels, no middle dots
joining facts: facts are separated by space. A game's real logo replaces its title when there is one.

## Layout

- **Top bar** (76u): mark, sections, memory, controller, clock, window controls. Left-aligned.
- **Inicio:** hero, main row, Quick Resume, Seguir jugando, Favoritos, Tu equipo.
- **Biblioteca:** filters and covers; the selected game's panel stays on the right.
- **Quick Resume:** sessions left, inspector right.
- **Ficha:** hero, then Quick Resume on the left and tests, saved states and facts on the right.
- **Overlay:** a left panel, 30 % of the screen. The game stays visible beside it.

Breakpoints: 1280px drops the memory bar, 1100px stacks the two-column screens, 900px hides the library
panel.

## Elevation

Panels are flat. Only what floats casts a shadow: dialogs, menus, the overlay and the focused cover.
When the page scrolls, the backdrop dims so text never sits on bright art.

## Components

- **Buttons:** 8u corners. Star (white), default (dark with a hairline), quiet (no fill), danger (red
  tint, only inside a confirmation). Press feedback between 100 and 160 ms.
- **Tile:** 226u square to 402u open in 300 ms. The wide art is always full size and is uncovered, not
  stretched.
- **State chip:** top-left on the art, solid dark ground, coloured dot plus word.
- **Focus ring:** white, 3u, with a dark separator so it reads on white art. Strong with keyboard and
  controller, faint with the mouse.
- **Destructive dialogs:** focus starts on Cancelar. The agent writes the text.

## Motion

Strong ease-out, no bounce. Transform and opacity, except the tile's width. The one authored moment is
the tile opening while the backdrop crossfades. Nothing staggers on keyboard navigation.
`prefers-reduced-motion` and Ajustes → Rendimiento both turn it off.

## Do's and Don'ts

- **Do** say "no medida" when the agent could not measure something.
- **Do** keep text at 4.5:1 or better over every surface.
- **Do** give each empty state a next step.
- **Don't** use a colour without its icon and word for memory and disk.
- **Don't** show RAM or VRAM figures for a session that is on disk: nothing is running.
- **Don't** write a colour in a component. Use a token.
- **Don't** copy a console vendor's logo, icons, sounds or layout one to one.
