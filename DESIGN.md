---
name: NOVA HUB
description: A planetarium at showtime — the dome is dark, the chosen game is projected across it, and whatever has focus flares like a new star.
colors:
  sky-0: "#04060d"
  sky-1: "#080c19"
  sky-2: "#0e1428"
  sky-3: "#161e3a"
  sky-4: "#202a4d"
  edge: "rgba(214, 224, 255, 0.09)"
  edge-strong: "rgba(214, 224, 255, 0.18)"
  graticule: "rgba(188, 204, 255, 0.11)"
  text: "#eef0fb"
  text-2: "#b2b8d6"
  text-3: "#8b92b6"
  starlight: "#fff1d6"
  starlight-ink: "#17120a"
  nova: "#ff5a7e"
  nova-ink: "#23050d"
  ok-oiii: "#4fe0c3"
  warn-sodium: "#ffb547"
  bad: "#ff6b57"
  info: "#9cc8ff"
typography:
  display:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "clamp(3.25rem, 2rem + 4.6vw, 6rem)"
    fontWeight: 800
    lineHeight: 0.95
    letterSpacing: "0.002em"
    fontVariation: "\"wdth\" 125"
  headline:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "clamp(2rem, 1.4rem + 1.8vw, 3rem)"
    fontWeight: 800
    lineHeight: 1
    fontVariation: "\"wdth\" 125"
  label:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 760
    letterSpacing: "0.18em"
    fontVariation: "\"wdth\" 125"
  catalog:
    fontFamily: "Archivo Variable, Geist Variable, sans-serif"
    fontSize: "14px"
    fontWeight: 650
    letterSpacing: "0.08em"
    fontVariation: "\"wdth\" 118"
  body:
    fontFamily: "Geist Variable, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "1rem"
    fontWeight: 400
    lineHeight: 1.5
  meta:
    fontFamily: "Geist Variable, Segoe UI Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
rounded:
  sm: "6px"
  md: "10px"
  lg: "14px"
  pill: "999px"
spacing:
  gutter: "clamp(28px, 4.2vw, 88px)"
  row-gap: "clamp(28px, 3vh, 44px)"
  tile-w: "clamp(150px, 10.5vw, 220px)"
  strip-gap: "20px"
components:
  button-star:
    backgroundColor: "{colors.starlight}"
    textColor: "{colors.starlight-ink}"
    rounded: "{rounded.pill}"
    height: "42px"
    padding: "0 18px"
  button-default:
    backgroundColor: "rgba(214, 224, 255, 0.08)"
    textColor: "{colors.text}"
    rounded: "{rounded.pill}"
    height: "42px"
    padding: "0 18px"
  button-glass:
    backgroundColor: "rgba(8, 12, 26, 0.62)"
    textColor: "{colors.text}"
    rounded: "{rounded.pill}"
    height: "42px"
  button-danger:
    backgroundColor: "{colors.bad}"
    textColor: "#2a0905"
    rounded: "{rounded.pill}"
    height: "42px"
  tab:
    textColor: "{colors.text-2}"
    rounded: "{rounded.pill}"
    height: "40px"
    padding: "0 16px"
  tab-active:
    backgroundColor: "rgba(214, 224, 255, 0.08)"
    textColor: "{colors.text}"
    rounded: "{rounded.pill}"
  tile-art:
    backgroundColor: "{colors.sky-2}"
    rounded: "{rounded.md}"
    width: "{spacing.tile-w}"
  panel:
    backgroundColor: "rgba(8, 12, 25, 0.78)"
    rounded: "{rounded.lg}"
    padding: "24px 26px"
  search:
    backgroundColor: "rgba(8, 12, 26, 0.62)"
    textColor: "{colors.text}"
    rounded: "{rounded.pill}"
    height: "42px"
---

# Design System: NOVA HUB

## Overview

**Creative North Star: "The Planetarium at Showtime"**

NOVA is watched from a couch or a desk, at night, on a big screen two or three metres away, with a controller in hand. The room is dark, so the interface is a dome of deep sky. The game you were last playing is projected across it full-bleed, and whatever holds focus lights up like a new star: a four-point flare in NOVA's rose blooms at its corner and a warm starlight ring settles around it. Everything else stays quiet so the game's own art carries the screen.

The structure is a star atlas. A faint celestial graticule (curved right-ascension and declination lines, a dashed ecliptic) is the horizon between the projection and the rows. Titles are set in the widest cut of Archivo like the lettering on an atlas plate. Catalog lines sit directly beneath them as tracked small capitals (source · state · time). Reading text is Geist. Surfaces are night-sky panes with a hairline edge of starlight, never stacks of frosted glass.

Density follows the mode. Home and the game detail are projection: the art leads. Biblioteca, Quick Resume and Ajustes are operating rooms: scannable rows, honest numbers, every action one press away. NOVA does not imitate a console vendor's dashboard. It refuses the category default of rounded app tiles over a blurred wallpaper with one brand-coloured ring.

**Key Characteristics:**
- A deep blue-black dome; the selected game's art is crossfaded across it.
- A celestial graticule as the structural horizon.
- Wide Archivo display lettering with a tracked catalog line under it.
- Starlight warm-white for the one primary action and for the focus ring.
- H-alpha rose for NOVA's own emission: active states, counts and the flare.
- Exponential ease-out, transform and opacity only, nothing bounces, everything can be switched off.

## Colors

A night sky with three emission lines: the palette is almost entirely blue-black, lit by starlight and by the emission colours of real nebulae.

### Primary
- **Starlight** (`starlight`): fills the single primary action on a screen (Jugar, Reanudar, Ir al juego) and draws every focus ring. Its ink is **Starlight Ink** (`starlight-ink`).
- **H-alpha Rose** (`nova`): NOVA's own emission colour. It marks the active tab dot, counts, the suspended state, toggles that are on and the focus flare. It is the default accent; Ajustes → Apariencia can swap it for Info Blue, OIII Teal or Sodium Amber via `data-accent`.

### Secondary
- **OIII Teal** (`ok-oiii`): the "ok" state. Used for "Jugando", stable memory pressure and the system dot.
- **Sodium Amber** (`warn-sodium`): the warning state. Used for "en segundo plano", "reanudando" and tight memory.

### Tertiary
- **Flare Red** (`bad`): errors, failed sessions and destructive buttons only.
- **Info Blue** (`info`): informational notes; also the alternative "starlight" accent.

### Neutral
- **Deep Sky** (`sky-0` → `sky-4`): the five grounds, from the page field (`sky-0`) up to raised panes (`sky-4`). The body sits on `sky-0`.
- **Star Edge** (`edge`, `edge-strong`): the 1px hairlines on panes, inputs and buttons; the stronger edge marks hover and secondary buttons.
- **Graticule Line** (`graticule`): the celestial grid only.
- **Sky-tinted Text** (`text`, `text-2`, `text-3`): primary, secondary and tertiary text. All three are tinted toward the sky; none is a neutral grey.

### Named Rules
**The One Star Rule.** Each screen has exactly one starlight-filled button: the action the player most likely wants. Everything else is a default, glass or quiet button.

**The Emission Rule.** Rose, teal and amber are states, not decoration. A colour that appears without a state behind it is a defect.

## Typography

**Display Font:** Archivo Variable at `wdth` 125 (fallback Geist Variable, sans-serif)
**Body Font:** Geist Variable (fallback Segoe UI Variable, Segoe UI, system-ui)
**Label/Mono Font:** Cascadia Mono / Consolas, only for paths, launch commands and other literal data

**Character:** Expanded, heavy atlas capitals against a calm, neutral reading face. The width carries the drama, so the display never needs effects.

### Hierarchy
- **Display** (800, `clamp(3.25rem, 2rem + 4.6vw, 6rem)`, line-height 0.95): the projected game title on Home and the game detail. Uppercase, balanced, at most two lines.
- **Headline** (800, `clamp(2rem, 1.4rem + 1.8vw, 3rem)`): page titles (Biblioteca, Quick Resume, Ajustes) and the selected session's name.
- **Label** (760, 0.8125rem, tracked 0.18em, uppercase): row titles such as QUICK RESUME and JUMP BACK IN. These are headings in their own right, never eyebrows above another heading.
- **Catalog** (650, 14px, `wdth` 118, tracked 0.08em, uppercase): the line directly under a display title, reading source · state · time.
- **Body** (400, 1rem / 1.5): descriptions and settings help, kept to about 62ch.
- **Meta** (400, 0.875rem): tile captions, timestamps and numbers (`tabular-nums`).

### Named Rules
**The Under-the-Title Rule.** Catalog information goes beneath the title it describes, never above it. Nothing labels a heading from above.

**The No-Effects Rule.** No text shadows, gradient text or outlines on display type. Contrast comes from the dome's dark left side.

## Layout

The window is a three-row grid: a 64px top bar, the scrolling view, and the dome behind both. The page gutter is fluid (`gutter`) and every row, title and strip aligns to it.

On Home the hero fills about 62% of the viewport height, with copy anchored bottom-left. The first row of covers rides up onto the hero's base, so the covers cross the bottom fade of the projection. Rows are horizontal strips of 2:3 covers (`tile-w`, 20px apart) with `row-gap` between them. Quick access ends the page as a single four-column legend strip, not cards.

Biblioteca and Ajustes use a left index column with the content to its right. Below 1100px the index collapses above the content. The minimum window is 1100 × 680. Below 1280px the four-column legend becomes two columns and the RAM readout leaves the top bar. From 2400px wide (QHD and ultrawide) the covers grow to at most 260px and the display title is capped at 1200px, so text never stretches across an ultrawide.

Compact density (`data-density="compact"`) narrows covers and row gaps; it never changes the type scale.

## Elevation & Depth

Depth is optical, not material. The dome is the farthest layer: the game art plate is blurred for covers or sharp for hero art, masked to fade downward, and crossfaded over 700ms. The graticule sits on top of it. Panes are translucent sky (`rgba(8, 12, 25, 0.78)`) with a hairline edge and no blur stacks. Covers are the only elements that cast shadows, because they are objects held up in front of the sky.

### Shadow Vocabulary
- **Lift** (`box-shadow: 0 18px 40px -16px rgba(0,0,0,0.75), 0 4px 10px -4px rgba(0,0,0,0.5)`): covers at rest.
- **Focus lift** (`box-shadow: 0 26px 50px -18px rgba(0,0,0,0.85), 0 0 0 1px rgba(255,241,214,0.25)`): the focused cover, together with `translateY(-6px) scale(1.05)`.
- **Pop** (`box-shadow: 0 30px 80px -24px rgba(0,0,0,0.85)`): dialogs.

### Named Rules
**The Held-Up Rule.** Only things you can pick (covers, dialogs) cast shadows. Panes, bars and buttons stay flat on the sky.

## Shapes

Pills for anything you press: buttons, tabs, the search field and segmented choices (`rounded.pill`). Covers and inputs use a gentle 10px radius (`rounded.md`), panes 14px (`rounded.lg`), and small chips 6px (`rounded.sm`). Borders are always the full 1px star edge, never a bar down one side. The recurring silhouette is the four-point star, which serves as the NOVA mark and the focus flare.

## Components

### Buttons
- **Shape:** full pill (`rounded.pill`), 42px tall, 48px in the hero (`btn--lg`).
- **Primary (star):** starlight fill with starlight ink, weight 700. It brightens to #fff8ea on hover.
- **Default:** a faint starlight wash with a hairline edge.
- **Glass:** a deep sky wash (`rgba(8,12,26,0.62)`) with the strong edge, for actions laid over art.
- **Danger:** flare-red fill, used only for confirmed destructive actions.
- **Quiet:** transparent, for tertiary actions such as Eliminar or Historial.
- **States:** press scales to 0.97; keyboard or controller focus draws a 2px starlight outline. Hero actions never wrap.

### Cover Tile (signature)
- **Art:** 2:3, `rounded.md`, with the Lift shadow. Suspended games are dimmed (saturate 0.6, brightness 0.72), never greyed out.
- **State chip:** a dark pill on the art's lower-left with a coloured dot (teal for playing, rose for suspended, amber for background or resuming).
- **Focus:** the cover lifts and scales to 1.05, the starlight ring settles 4px outside it, the rose flare blooms at the top-left corner, and the dome crossfades to that game.

### The Flare (signature)
A 30px four-point star in the accent colour sits at the focused element's corner. It scales from 0 to 1 and rotates from −45° to 0° over `--t-med` with exponential ease-out, with no overshoot. With motion reduced or off it simply appears.

### Panes
- **Corner style:** `rounded.lg`. **Background:** translucent sky. **Border:** full hairline edge. **Padding:** 24px 26px.
- **Title:** label style (wide Archivo, tracked, uppercase).

### Inputs / Fields
- **Search:** pill, deep sky wash, strong edge; the border turns starlight while focused. The library opens it with X, Ctrl+F or `/`.
- **Selects and segmented choices:** pills; the selected segment is filled with starlight.

### Navigation
- **Top bar:** the NOVA mark at left. Pill tabs sit at centre with LB/RB hints; the active tab gets a faint wash and a rose dot beneath it, and the Quick Resume count is a rose badge. RAM, controller and clock sit at right, followed by window controls when frameless.
- **Index columns (Biblioteca, Ajustes):** stacked items; the selected one gets a rose-tinted wash and its count turns rose.

### Quick Access Legend
A single strip ruled top and bottom with the star edge, split into four entries by vertical hairlines. Each entry has a 16px title and a one-line live reading. It contains no big numbers and no cards.

## Do's and Don'ts

### Do:
- **Do** project the selected game's real art across the dome, falling back to its cover (blurred) and then to a hue drawn from its name.
- **Do** keep exactly one starlight-filled action per screen (The One Star Rule).
- **Do** set catalog information under the title as tracked small caps: source · state · time.
- **Do** keep motion to transform and opacity with `cubic-bezier(0.16, 1, 0.3, 1)`, and honour `prefers-reduced-motion` plus the Rendimiento switch.
- **Do** show "no medible" or "no disponible" when the agent cannot measure something; never fill the gap with a plausible number.

### Don't:
- **Don't** put a label above a heading (eyebrow/kicker); row titles are the headings.
- **Don't** build sections from same-size cards with a big number and a small label; use rows, panes or the legend strip.
- **Don't** add text shadows, gradient text or glow to display type.
- **Don't** use frosted-glass blur stacks; panes are translucent sky with a hairline edge.
- **Don't** let anything bounce or overshoot, including the flare.
- **Don't** copy a console vendor's dashboard: no rounded app-tile grid over a blurred wallpaper with a single brand ring.
