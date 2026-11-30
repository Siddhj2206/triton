# Triton Roadmap

Status: active, November 2026.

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
| `triton` | **Phase 1B done; compact redesign next** | Main shell daemon (bar, panels, OSD, notifications, launcher, clipboard, wallpaper, power, capture, polkit, idle, night light, theming, `triton msg` CLI) | Builds surfaces from `triton-kit` + engine layout; design values come from tokens, never hard-coded (ADR-0006) |
| `triton lock` | **Done, first pass** (see `docs/design-spec.md`) | `ext-session-lock-v1` + PAM, a separate process of the `triton` binary (crash-isolated from the shell) | Reuses `triton-kit` login components; no D-Bus |
| `triton greeter` | **Done, first pass** (see `docs/design-spec.md`) | `greetd` login screen, its own process of the `triton` binary | Reuses `triton-kit` login components; the greetd protocol lives in `triton-services` |

*(Extract a shared `triton-config` crate only when a second consumer—e.g. `triton-settings`—actually needs it, per `docs/rust-conventions.md` §3.)*

---

## 3. System Stack

One choice per job. Triton talks to each directly (D-Bus, Wayland, niri IPC) and never shells out in hot paths.

| Job | Provider | Triton's part |
|---|---|---|
| Compositor, blur, overview, screencast | niri ≥ 26.04 (`ext-background-effect-v1`, `optional=true` includes) | Generated include files (ADR-0004), niri IPC event stream |
| Session start | `niri-session` + systemd user units | `triton.service` bound to `graphical-session.target` |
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

Every milestone ends with `mise run check` green (the gate is defined in `mise.toml`).

### Phase 0 — Foundations ✅ Complete
- ✅ `triton-design`: zero-dep token crate generated from `tokens.json`.
- ✅ `triton-engine`: complete Wayland + GLES3 SDF engine with first-class `Animator`, corner LUT, wave SDF, image pass, FBO `LayerCache`, buffer-age damage, `etagere` glyph atlas, `TimerScheduler`.
- ✅ Design audit: all 30 boards mapped and conflicts resolved in `docs/design-spec.md`.
- ✅ Workspace cleaned: `triton-kit` extracted, zero `iced` deps anywhere.

### Phase 1A — `triton-kit` Component Library & Visual Runner ✅ Complete
Complete Material 3 Futura component library in `crates/triton-kit` (`#![forbid(unsafe_code)]`), backed by headless tests, a 6-section interactive `showcase` gallery, a Rune-style headless dev loop in `triton-engine`, and an isolated nested-niri visual runner:
- ✅ **Surfaces & layout:** `panel`, `island`, `shadow_gutter`, `card`, `dialog`, `scrim`, `empty_state`, `list_group` / `list_row` (24/6 radii), `scroll_area` (auto-widening 4→10 px draggable scrollbar, scroll-aware `edge_fade`), `divider`.
- ✅ **Buttons & controls:** `button` (all tones × 4 sizes + veil), `icon_button`, `chip`, `toggle_tile` (`r36↔r20` morph), `segmented` (incl. `LargeVeil`), `power_menu`, `switch`, `checkbox`, `radio`, `slider` (continuous, stepped, on-glass).
- ✅ **Inputs:** `text_input`, `search_field` (mode wave-disc + keycap hint), `password_field` (masked dots, eye-reveal, submit disc, wrong-password shake, live Caps Lock chip).
- ✅ **Chrome, progress & overlays:** `pill`, `status_pill`, `overflow_pill`, `icon_disc`, `wave_avatar` / `wave_avatar_image`, `wavy_progress`, `wavy_ring`, `level_meter`, `badge` / `badged`, `keycap`, `hint_bar`, `menu` (concentric rows + submenus), `tooltip`, `toast_card`.
- ✅ **Headless dev loop & isolated visual runner:** `triton-engine` offscreen `Egl::headless` → PNG snapshots + semantic `tree_json()` + key-addressed `HeadlessSession` scripts (`showcase --snap --tree`), plus `mise run dev` isolated nested-niri session (`dev/nested/session.sh` + `dev/nested/niri.kdl`) for real compositor blur/shadow QA without touching the host session.

### Phase 1B — `triton` Core Daemon, Bar, OSD & Wallpaper ✅ Complete
Stood up `crates/triton` cleanly from scratch:
- Single-process `ShellApp` host with declarative surface reconciliation (`(Role, OutputName)` → `SurfaceSpec`), niri IPC event thread, `triton msg` CLI socket, and owned niri config writer (`triton/index.kdl`, `binds.kdl`, `colors.kdl`, `layer-rules.kdl`).
- **Bar:** autohide (2 px reveal edge, 120 ms / 300 ms fullscreen / 600 ms hide), pinned 56 px Mica strip, hidden (`Super+B`), workspaces, focused title (edge-faded), clock, status pill, bell.
- **OSD:** morph-in-place Glass pill (1.2 s hold, pointer-transparent) for volume, brightness, mic, layout, workspace, low battery.
- **Wallpaper & Color Pipeline:** per-output background surface with 200 ms crossfade, adaptive Mica luminance check, `material-colors` extraction → live shell theme + GTK3/4 CSS + `colors.kdl`.
- **Systemd user unit** (`triton.service`) + `--real-services` vs fake dev backend flag.

### Phase 1R — Compact Redesign ⏳ In progress
Two reasons: the engine gained a generic `Animator`, rotation, gradients, paths and a retained layout tree after the shell was written, and building the same design as a daily shell (callisto, a QML and Hyprland sibling) showed the boards' sizes are too large. Sizes and layouts: `docs/design-spec.md`.
- ✅ Compact tokens; component sizes moved out of kit literals into `tokens.json`; kit deflated and checked in the showcase gallery.
- ✅ Bar and OSD rebuilt compact: wave launcher button, divider and window glyph in the left island, OSD number.
- ✅ Surfaces linger through their exits, the engine cuts long text, and scrolling, right and middle click and hover are the engine's.
- Per-wallpaper legibility alpha replaces the Mica brightness threshold.

### Phase 1C — Interactive Surfaces on fake data ⏳ Next
Every surface is built against the fake backend first, so engine and kit gaps show up before any service work. Gaps found are logged in `docs/engine-requests.md`.
- ✅ **Popover host:** full-output overlay, outside click and `Esc` dismiss, exclusive keyboard, enter and exit, bar held open. Still written for Quick Settings; generalise it with the second panel.
- ⏳ **Quick Settings** (done: title, battery, settings button, tiles, sliders, drill pages, media row, empty states; next: footer): 340 px r24 Glass panel (title, battery, settings; footer with All settings and power), up to 2×2 toggle tiles, sliders, in-place Wi-Fi/Bluetooth/Sound sub-pages, empty/offline states.
- **Launcher:** 720 px Thick Glass modal without scrim, fuzzy app/window/command (`>`) / math (`=`) search, scope chips, top-hit card, keycap footer, no-results state. Brings the desktop-entry lookup that also gives the bar real app icons.
- ✅ **Notifications:** top-right toasts (newest 4, 6 s hover-pause, "N more" pill), inline reply and progress, grouped Notification Center (380 px), DND (`triton msg dnd`), empty state. The `org.freedesktop.Notifications` server feeds them. DND survives restarts. Incoming calls have their own card. Still to do: sender-only text on the lock screen.
- **Power Menu:** connected button group (focused cell grows to labeled pill), keyboard nav (`←→`, `1–5`, `Enter`, `Esc`).

### Phase 1D — Real services
- One `current_thread` tokio runtime, bounded channels, the fake and real backends behind one seam: NetworkManager, BlueZ, UPower, `power-profiles-daemon`, `systemd-logind`, audio (PipeWire/WirePlumber).
- ✅ The `org.freedesktop.Notifications` server.

### Phase 1E — Session Security (Lock, Polkit, Idle, Night Light)
- ✅ **Engine extension:** `ext-session-lock-v1` surfaces in `triton-engine::platform`.
- ✅ **`triton lock`:** separate process using `triton-kit` auth components + PAM, blurred wallpaper, clock, wrong-password shake; started by the shell on request, logind, idle and sleep. Still to do: sender-only notifications, media, fingerprint. Real PAM authentication has not been tried on a session yet.
- ✅ **Polkit agent** (`org.freedesktop.PolicyKit1.AuthenticationAgent`), **idle** (`ext-idle-notify-v1` dim → lock → suspend; ✅ dim, lock and screens off; no automatic suspend yet), **night light** (`wlr-gamma-control`) ✅ a fixed 4000 K warm-up from the Quick Settings tile and the launcher; a schedule and temperature are still to do.

**Phase 1 done when:** you can log into `niri-session` and daily-drive Triton end to end.

### Phase 2 — Complete Shell
✅ Media pill + popover (MPRIS), ✅ clipboard history (`Super+V`, sensitive masking + 30 s TTL), ✅ SNI tray popover with DBusMenu menus, ✅ post-capture screenshot card (capture itself is niri's own UI), ✅ wallpaper bottom-shelf picker, dynamic day/dusk/night sets, ✅ mic-in-use and screen-share chips, recording bar chip, ✅ rich notifications (inline reply, progress, call), ✅ 5 s cancellable power countdown on a wavy ring and a note naming logind shutdown inhibitors (`org.gnome.SessionManager` interception not built: Wayland has no list of unsaved documents), ✅ workspace preview popover (icon and title tiles).

### Phase 3 — Settings
- ✅ **Engine extension:** `xdg-shell` floating toplevel window support to `triton-engine::platform`.
- ✅ **Settings window:** part of the `triton` process rather than a `triton-settings` binary, so it shares the live state and services. 920×640 floating, sidebar and pane, search, live apply, kept in `triton/config.kdl`.
- ✅ Pages: Appearance, Bar & Shell, Network, Bluetooth, Sound, Displays (brightness, night light), Power, Shortcuts (read only), Notifications, About.
- Still to do: Windows, Mouse & touchpad, Apps, Users, keyboard layouts and shortcut editing with conflict detection, display arrangement.

### Phase 4 — Login (`triton greeter`)
- ✅ Under `greetd`: user picker (112 px selected wave avatar), session picker, power controls. It is a subcommand beside `triton lock` rather than a crate of its own. Still to do: keyboard layout picker, fingerprint, machine status, the signed-in user's wallpaper and scheme.

### Phase 5 — Switcher, Overview & 1.0 Polish
- **Window Switcher:** ✅ MRU across workspaces, tap-swap / 120 ms hold, same-app mode, icon cards. Still to do: compact tiles (9+), private-window blur, type-to-find, live previews once niri ships toplevel capture (niri's own switcher, now off, has them).
- **Overview chrome:** workspace labels, window pills, type-to-launch bar over niri's overview.
- **1.0 gate:** accessibility pass (AT announcements for OSD/toasts, `reduce_motion` sweep), memory & idle-CPU soak.

### After 1.0
Screen recording pipeline, screenshot markup editor, Users page (AccountsService), per-display wallpaper polish, user theme templates.

---

## 5. Known Risks & Open Items

- **Window live previews** depend on a niri release carrying `ext-image-copy-capture` toplevel (merged upstream post-26.04); icon-card fallback is designed in.
- **Audio native deps:** prefer native `libpipewire` / `libpulse` via `nx` when starting Phase 1D. Shelling out to `wpctl`/`pactl` off the hot path (named thread, on user action or event) is an acceptable fallback.
- **Light-scheme hexes** in `tokens.json` are hand-picked; regenerate via `material-colors` in Phase 1B and verify contrast against the boards.
- **Blur correctness:** never set rule-side `blur true` (or combine `geometry-corner-radius` with rule-side blur) on Triton `layer-rule` blocks — `blur true` forces niri to blur the entire rectangular layer surface including transparent shadow gutters, overriding `ext-background-effect-v1`. Use only `xray false` in niri `layer-rule` and let `triton-engine` submit shaped rounded blur regions via `ext-background-effect-v1` directly (see `dev/nested/niri.kdl` and `docs/research/niri-layer-blur-alpha.md`).
