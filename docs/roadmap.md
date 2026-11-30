# Triton Roadmap

Status: active, 30 November 2026. Every planned surface exists; what is left is trying it on a real session, filling gaps, and polish.

This document is the single orientation map for every session: **what exists today, how the crates fit together, what we build next, and in what order.**
For exact visual tokens, materials, radii, springs, and resolved board conflicts, see `docs/design-spec.md`. For coding standards, see `docs/rust-conventions.md`. For architecture decisions, see `docs/adr/` (especially ADR-0006 and ADR-0008).

*(Note: The retired iced implementation is archived untouched on branch `archive/iced-shell`. We are architecting Triton cleanly from scratch on `triton-engine`.)*

---

## 1. What Triton is

Triton is a desktop environment built on **niri**. It owns the session from greeter to power-off: the shell surfaces, lock screen, login greeter, notifications, theming, settings app, and niri's configuration.

It does **not** ship its own apps. Files, terminal, editor, and viewers are stock GNOME apps re-skinned (never re-laid out) via generated matugen-style `gtk.css`.

**Scope rule:** if GNOME Shell or `gnome-control-center` does it and niri does not, Triton does it. If a GNOME app does it, Triton does not.

---

## 2. Workspace Architecture (4-Layer Stack)

One-way dependency flow — never invert it. A missing primitive goes in the engine and a missing styled component in the kit; neither needs special permission.

```
crates/triton-design   (0 runtime deps: tokens, schemes, springs, wave, fonts)
        │
        ▼
crates/triton-engine   (shell-agnostic Wayland + GLES3 UI engine: primitives, no styled widgets)
        │
        ▼
crates/triton-kit      (shared Material 3 Futura component library, 0 D-Bus/tokio)
        │
        ▼
Binaries: triton (with `triton lock` and `triton greeter`)
```

| Crate | Status | Responsibility | Boundaries |
|---|---|---|---|
| `triton-design` | **Done** | Generated constants from `tokens.json`, `Color`, `Scheme`, `Material`, `Spring`, `Wave`, embedded fonts | Zero runtime dependencies |
| `triton-engine` | **Done** (see `docs/engine-guide.md`) | SCTK 0.21 + calloop + dynamic EGL/GLES3 SDF renderer, Figma 256×256 corner LUT, 9-lobe wave SDF, analytic capsule/polyline SDF, Gaussian `erfc` shadows, textured image pass, `LayerCache` FBOs, `EGL_BUFFER_AGE_KHR` damage, single-commit vsync pacing, retained Taffy layout tree, generic `Animator` (springs, cubic-Bézier tweens, stagger, presence, keyframes, clocks), subtree rotation, linear/radial/conic gradients, Bézier `Path` + `path()` element (fill/stroke/dash/trim/morph/SVG data, cached coverage masks), `etagere` LRU glyph atlas, `TimerScheduler`, `StableExtent`, plus Rune-style headless dev loop (`NodeInfo`/`tree_json`, `HeadlessSession` + JSON `Script`, `Egl::headless` → offscreen PNG) | No styled (Material) components — those live in the kit; `unsafe` only for FFI in `platform/`, `gpu/` and `text/` uploads |
| `triton-kit` | **Done** | Shared Material 3 Futura components (inventory: `crates/triton-kit/src/lib.rs`) + interactive 6-section `showcase` (`--snap`/`--tree` + `mise run dev`) | `#![forbid(unsafe_code)]`; zero D-Bus, tokio, or niri IPC; tested headlessly |
| `triton` | **Surfaces and services built; not yet daily-driven** | Main shell daemon (bar, panels, OSD, notifications, launcher, clipboard, wallpaper, power, switcher, Settings, polkit, idle, night light, theming, `triton msg` CLI) | Builds surfaces from `triton-kit` + engine layout; design values come from tokens, never hard-coded (ADR-0006) |
| `triton-services` | **Done, first pass** | System integrations on one services thread (D-Bus and Wayland), the fake and real backends behind one seam, the greetd protocol | No UI |
| `triton lock` | **Done, first pass** (see `docs/design-spec.md`) | `ext-session-lock-v1` + PAM, a separate process of the `triton` binary (crash-isolated from the shell) | Reuses `triton-kit` login components; no D-Bus |
| `triton greeter` | **Done, first pass** (see `docs/design-spec.md`) | `greetd` login screen, its own process of the `triton` binary | Reuses `triton-kit` login components; the greetd protocol lives in `triton-services` |

*(Extract a shared `triton-config` crate only when a second consumer—e.g. `triton-settings`—actually needs it, per `docs/rust-conventions.md` §3.)*

---

## 3. System Stack

One choice per job. Triton talks to each directly (D-Bus, Wayland, niri IPC) and never shells out in hot paths.

| Job | Provider | Triton's part |
|---|---|---|
| Compositor, blur, overview, screencast | niri ≥ 26.04 (`ext-background-effect-v1`, `optional=true` includes) | Generated include files (ADR-0004), niri IPC event stream |
| Session start | `niri-session` + systemd user units | `triton.service` started with niri, stopped with the graphical session |
| Login / Lock / Auth | `greetd`, `ext-session-lock-v1`, PAM, `fprintd` | `triton greeter`, `triton lock`, shared `triton-kit` auth field |
| Privilege prompts | `polkit` | `triton` acts as the polkit authentication agent |
| Audio | PipeWire + WirePlumber | Volume, devices, mic-in-use, OSD |
| Network / Bluetooth | NetworkManager, BlueZ | Toggles, lists, connect/disconnect |
| Power / Battery / Brightness | UPower, `power-profiles-daemon`, `systemd-logind` | Indicators, power saver, brightness, power menu, inhibitors |
| Night light / Idle | `wlr-gamma-control`, `ext-idle-notify-v1` | Gamma ramp + dim → lock → suspend |
| Clipboard / Media / Tray | `wlr/ext-data-control`, MPRIS, StatusNotifierItem | Clipboard history, media pill/popover, tray overflow |
| Notifications | `org.freedesktop.Notifications` | `triton` is the notification server |
| Colors | `material-colors` crate (in-process) | Wallpaper → scheme → shell + GTK3/4 CSS + gsettings + niri colors |
| Fonts | Google Sans Flex, Jost, JetBrains Mono, Material Symbols Rounded | Embedded in `triton-design` (static weights) |

---

## 4. Phased Build Plan

Every milestone ends with `mise run check` green (the gate is defined in `mise.toml`). What each surface does, and what it leaves out of its design board, is in `docs/design-spec.md`.

### Built

| Phase | What landed |
|---|---|
| 0 Foundations | `triton-design`, `triton-engine`, `triton-kit`, design audit of the 30 boards |
| 1A Components | The kit, its showcase, the headless dev loop and the nested-niri runner |
| 1B Daemon | Surface reconciliation, niri IPC, `triton msg`, owned niri config, bar, OSD, wallpaper and colour pipeline, `triton.service` |
| 1R Compact redesign | Compact tokens, engine `Animator`/rotation/paths adopted, exit animations, scrolling and text cutting in the engine |
| 1C Surfaces | Popover host, Quick Settings, launcher (apps, windows, `>` commands, `=` maths), notification toasts and center with DND, power menu |
| 1D Services | One `current_thread` tokio runtime: NetworkManager, BlueZ, UPower, power profiles, logind, audio (`pactl` off the UI thread), notification server |
| 1E Session security | `triton lock` (session lock + PAM), polkit agent, idle (dim, lock, screens off), night light |
| 2 Complete shell | Media, clipboard history, tray, screenshot card, wallpaper picker, privacy chips, rich notifications, shutdown countdown and inhibitor note, workspace preview |
| 3 Settings | Floating window in the `triton` process: Appearance, Bar & Shell, Network, Bluetooth, Sound, Displays, Power, Shortcuts (read only), Notifications, About |
| 4 Login | `triton greeter` under greetd: user and session pickers, power controls, `--demo` |
| 5 (part) | Alt+Tab window switcher |

### Next: clean up the repository

The engine rewrite and several changes of direction left things behind. Inventory taken 30 November 2026; nothing has been removed yet.

- **Two sets of design boards.** `references/Triton Shell-project/` (41 files, 1.7 MB) differs from `../callisto/references/`, which `AGENTS.md` says to build from. Kit doc comments still cite the old copy. Keep one, preferably inside this repository, since the build instructions now depend on a sibling checkout.
- **Pre-engine research.** `docs/research/` holds about 1,100 lines on Vulkan, software rendering and other stacks. `niri-layer-blur-alpha.md` mixes iced-era spikes (examples that no longer exist) with rules that still apply; keep the rules.
- **Old audit.** `docs/audits/dux-shell-and-noctalia.md` describes the iced build; `dux-shell-2026-11.md` supersedes it and lists which of its items were lost in the rewrite.
- **iced wording in code.** `triton-design` (`material.rs`, `shape.rs`, `fonts.rs`, `tests/fonts.rs`) still talks about iced.
- **Stale rules.** `docs/rust-conventions.md` lists the tokio services runtime as planned; it exists.
- **Unused tooling.** Check whether the `dev/boards` Chromium container and its `boards:*` mise tasks are still used.
- **Branches.** About 30 local branches are already contained in this one, `t3/niri-ipc-event-stream` is not (check it), two `t3` worktrees remain (one with uncommitted files), and this branch is far ahead of `master` and not pushed.
- **Large files.** `triton-engine`'s `platform/mod.rs` and `ui/mod.rs` and the shell's `bar.rs` are worth splitting.

### Next: make it a daily driver

Nothing here has run as someone's real session yet. `docs/audits/dux-shell-2026-11.md` has the evidence and fixes; its item numbers are in brackets.

Fix before the first real session:
- ✅ GTK colours go in `triton.css`, which the user's `gtk.css` imports (W1).
- ✅ Bar, lock and greeter clocks follow wall time across suspend, DST and timezone changes (W2).
- ✅ A shell restart or crash does not strand a locked session (W3).
- ✅ Audio resubscribes after PipeWire restarts (W4).
- ✅ Atomic writes follow symlinks and keep file modes (W5).
- ✅ Suspend on idle, with battery and mains timeouts (F1).
- ✅ `mise run install`: binary, `triton.service` (starts with niri only), PAM service, greetd files (F2). Not run on a real machine yet.

W2 and W3 were fixed from how Linux clocks and systemd cgroups behave, not from seeing them fail: try a suspend, and a shell restart while locked, on the first real session.

Then:
- Log into `niri-session` on a real machine and daily-drive it.
- Try real PAM authentication in `triton lock`, and `triton greeter` under a real greetd.
- Fix the engine gaps in `docs/engine-requests.md` that show on screen: lock is 1 s late, glyphs misplaced under scale, stale modifiers on keyboard enter.

### Then: robustness and daily-driver gaps (should have for 1.0)

- **Recovery:** re-register and reconnect after polkit, BlueZ or a name owner restarts; show failed actions on screen; bound notification image and clipboard memory (W6, W7, W13).
- **Integration:** `ActivationToken` on notification clicks, unit readiness and compositor binding, config reload that keeps hand edits, CLI cleanups (W9–W12).
- **Network and devices:** NetworkManager secret agent, hidden and enterprise Wi-Fi, VPN, Bluetooth passkey pairing, removable drives (F5, W8, F6).
- **Settings:** display configuration with confirm-or-revert, keyboard layouts, mouse and touchpad (F3, F4).
- **Shell:** clock calendar popover, external and keyboard brightness (F7, F8).
- **Reach:** input method support (`text-input-v3`), accessibility baseline (F10, F11).
- **Project:** `triton doctor`, CI, README and LICENSE (F12, F13).

### Then: gaps in what exists

- **Idle:** configurable dim and screen-off times; a warning fade before locking.
- **Night light:** schedule, temperature, and remembering it across restarts.
- **Lock:** sender-only notifications, media, status icons, fingerprint, unlock animation.
- **Greeter:** keyboard layout, fingerprint, machine status, the user's wallpaper and scheme, accessibility menu, second-factor prompts.
- **Settings:** Windows, Mouse & touchpad, Apps and Users pages; keyboard layouts; shortcut editing with conflict detection; display arrangement; auto light/dark, custom accent, contrast, materials.
- **Wallpaper:** dynamic day/dusk/night sets, per-display and lock wallpapers; per-wallpaper legibility alpha in place of the Mica brightness threshold.
- **Switcher:** compact tiles (9+), type-to-find, private-window blur, live previews once niri ships toplevel capture.

### Then: 1.0

- **Overview chrome:** workspace labels, window pills, type-to-launch over niri's overview.
- Localisation mechanism; accessibility pass (announcements for OSD and toasts, `reduce_motion` sweep).
- Memory and idle-CPU soak.

### After 1.0

Screen recording and its bar chip, screenshot markup editor, camera chip, user theme templates.

---

## 5. Known Risks & Open Items

- **Window live previews** depend on a niri release carrying `ext-image-copy-capture` toplevel (merged upstream post-26.04); icon-card fallback is designed in.
- **Audio native deps:** prefer native `libpipewire` / `libpulse` via `nx` when starting Phase 1D. Shelling out to `wpctl`/`pactl` off the hot path (named thread, on user action or event) is an acceptable fallback.
- **Light-scheme hexes** in `tokens.json` are hand-picked; regenerate via `material-colors` in Phase 1B and verify contrast against the boards.
- **Blur correctness:** never set rule-side `blur true` (or combine `geometry-corner-radius` with rule-side blur) on Triton `layer-rule` blocks — `blur true` forces niri to blur the entire rectangular layer surface including transparent shadow gutters, overriding `ext-background-effect-v1`. Use only `xray false` in niri `layer-rule` and let `triton-engine` submit shaped rounded blur regions via `ext-background-effect-v1` directly (see `dev/nested/niri.kdl` and `docs/research/niri-layer-blur-alpha.md`).
