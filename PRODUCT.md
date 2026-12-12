# Product

<!-- impeccable:product-schema 1 -->

> Inferred on 2026-12-03 from the owner's written briefs ("NOVA HUB — rediseño completo de
> interfaz console experience", the Quick Resume specs) and the repository. The owner said
> "procede" instead of an interview; facts marked *(inferred)* await confirmation.

## Platform

web

(Tauri 2 WebView on Windows 10/11. Desktop window, usually maximized or fullscreen, driven by
keyboard, mouse or an XInput controller.)

## Users

One PC gamer at a time, playing at a desk or from the couch on a TV, often with an Xbox-style
controller in hand and nothing else. They have games scattered across Steam, Epic, Xbox, GOG and
standalone executables, and want one place to pick a game, jump back into it, and switch between
several running games without restarting them. *(inferred: the owner is the first user; Spanish
UI.)*

## Product Purpose

NOVA HUB is a console-style home for a Windows gaming PC: a unified library of every installed
game plus **Quick Resume** — suspending a game in memory (or saving an emulator state to disk) and
bringing it back later exactly where it was. Success: from the couch, with only a controller, the
user reaches any game or resumes a suspended one in a couple of presses, and NOVA never lies about
what state a game is in.

## Positioning

Quick Resume for PC games, built on measured process state (NtSuspendProcess, verified threads,
measured memory) rather than promises: NOVA shows what it actually freed and retained, never
suspends anti-cheat or system processes, and never closes a game without permission. Launchers
(Steam Big Picture, Playnite) unify libraries; none of them suspends and resumes running games.

## Operating Context

- An independent agent process (`nova-agent`) owns sessions, processes and memory; the UI is a thin
  client over IPC. The UI must stay responsive while the agent works.
- NOVA Switcher overlay opens over a running game with a global hotkey (Ctrl+G on the owner's PC).
- Typical hardware: Ryzen 7 5700X, RTX 4060, 16 GB RAM; 1080p–4K displays, ultrawide possible.
- Sessions in memory do not survive a Windows reboot.

## Capabilities and Constraints

- Providers: Steam (full), custom games (exe, shortcuts, scripts, URIs); Epic/Xbox/GOG/Battle.net/
  Ubisoft/EA/Riot/Rockstar/Amazon/itch exist as source labels for custom games until their
  providers ship. Never invent integrations.
- Artwork kinds available locally: COVER, HERO, HEADER, LOGO (Steam cache or user-set). Many games
  have only a cover or nothing; the UI must compose a credible fallback without inventing images.
- Quick Resume states, memory metrics (RAM residente, WS privado, comprometida, VRAM dedicada y
  compartida, CPU while suspended), close / force close with confirmation, history — all must stay
  reachable. Unmeasured values read "no disponible", never 0.
- No admin rights, drivers, code injection, anti-cheat evasion, or fake data.
- Play time is not tracked yet (no data to show).

## Brand Commitments

- Name: **NOVA** / NOVA HUB; existing mark `public/nova-mark.svg`.
- Must not copy Xbox's identity, sounds or layout literally; Xbox screenshots are references for
  feel and structure only.
- Original sound identity (no extracted or downloaded third-party sounds).

## Evidence on Hand

- Real library data and artwork come from the agent at runtime; there is no bundled sample library.
  Demo screenshots must label any synthetic data as such.

## Product Principles

1. The game is the hero; NOVA's chrome recedes.
2. Controller-first: every action reachable with D-pad, A, B, X, Y, bumpers; focus never lost.
3. Truth over theater: show measured state; never claim a game is back before Windows confirms it.
4. Fast and quiet: no blocking waits, motion that serves navigation, sound that is felt more than
   heard.

## Accessibility & Inclusion

Readable from 2–3 m on a TV (large type, high contrast), `prefers-reduced-motion` and an in-app
switch to disable animation and sound, full keyboard operation.
