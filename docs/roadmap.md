# Roadmap

The goal: Sid uses Triton every day instead of dux-shell (DMS), on niri.
This file is the checklist. Work top to bottom (AGENTS.md, "How to work"),
tick items as they land, and keep it short: no history, no phases.

`[x]` done · `[~]` partly there (what is missing is said) · `[ ]` not started.
Every item links to its references through `docs/references.md`.

## What exists

Bar (workspaces, focused window, media, clock, status, tray, privacy chips),
Quick Settings (Wi-Fi, Bluetooth, sound, night light, brightness, volume),
launcher (apps, windows, commands, maths), notifications (toasts, center, Do
Not Disturb), OSD, media popover, clipboard history, screenshot card,
wallpaper picker and colours from the wallpaper (shell, GTK, niri), power
menu, Alt+Tab switcher, workspace preview, hotkey overlay, polkit agent, idle
(dim, blank, lock, suspend), night light, `triton lock` (PAM), `triton
greeter` (greetd), and a Settings window whose pages are mostly thin.

None of it has run as a real session yet.

## 1. Settings

Every page in the table in `docs/references.md`, really configuring niri and
the system. Niri settings are written to `~/.config/niri/triton/*.kdl`, like
dux-shell's `dms/*.kdl`.

- [x] **Displays:** arrangement (drag), resolution, refresh rate, scale,
  rotation, VRR, on/off; applied live, reverted after 20 s unless kept
  (GNOME); saved to `triton/outputs.kdl`. Still to try on the real session:
  the laptop screen, and a second monitor for the arrangement.
- [x] **Keyboard shortcuts:** every bind, from the user's config and Triton's,
  grouped and searchable; add a custom one (command or niri action), change
  one by pressing the new keys, remove, reset to default; warn on a conflict.
  Saved to `triton/binds.kdl`, which comes last, so it overrides a bind with
  the same keys. Still to try with a real keyboard: recording keys niri
  already binds.
- [x] **Keyboard:** layouts (add, remove, order), switching shortcut, repeat
  delay and rate, Num Lock at start, Compose and Caps Lock options; saved to
  `triton/input.kdl`. Layout indicator in the bar when there is more than one.
  Still to try on the real session: switching with the keys.
- [x] **Mouse & touchpad:** speed, acceleration, natural scroll, tap to
  click, disable while typing, click method; `triton/input.kdl`. Still to try
  on the real session.
- [x] **Network:** password prompt when NetworkManager asks (secret agent),
  hidden and enterprise Wi-Fi, VPN connections on and off. Still to try
  against the real NetworkManager.
- [x] **Bluetooth pairing** with PIN or passkey. Still to try with a real
  device.
- [x] **Battery:** charge limit ("preserve battery health") on the Power page
  (Sid limits to 90%); percentage and time left in the status area and Quick
  Settings. The limit asks for a password; not yet written on real hardware.
- [x] **Power:** idle dim and blank times, lid closed and power button
  actions. Lid and power button still to try on the real session.
- [x] **Appearance:** light and dark on a schedule, cursor theme and size,
  icon theme.
- [x] **Windows:** niri layout (gaps, focus ring, border, corner radius,
  default column width, centring) and window rules (open floating or
  maximized); `triton/layout.kdl`. Still to try on the real session, over
  DMS's `layout.kdl`.
- [x] **Night light:** schedule (sunset to sunrise or set times) and
  temperature. Still to see on a real screen.
- [x] **Notifications:** per-app on and off and banners; lock screen
  notifications (app names and counts) on or off. Still to see with real
  applications and on the real lock screen.
- [x] **Apps:** default apps (`mimeapps.list`), autostart
  (`~/.config/autostart`). Still to try on the real session.
- [x] **Privacy & security:** screen lock delay, lock on suspend. Still to
  try with a real suspend.
- [x] **Users:** name, avatar, password, fingerprint enrollment. Still to try
  on the real session: changing the password and enrolling a finger.
- [x] **Date & time, Region:** time zone (automatic), 12 or 24 hour,
  language, formats, and units (metric or imperial) apart from the formats.
  Automatic time zone needs `mise run install` (GeoClue
  is told of Triton there); still to try on the real session. The greeter
  stays 24-hour.
- [x] **Sound:** per-app volume, alert sound. Still to hear on the real
  session.
- [x] **Settings search** finds every option, not only page names.
- [x] Removable drives: a notification on insert with Open and Eject. Still to
  try with a real drive.

## 2. Sign-in and the greeter

- [x] **Fingerprint** on the lock screen (beside the password) and the polkit
  prompt (as its PAM stack asks for it); enrollment on the Users page. The
  greeter shows what PAM says, but this system's `greetd` stack leaves
  fingerprint out so that the login keyring unlocks. Still to try with a
  finger on the real session.
- [x] **Security key (U2F)** where PAM offers it: the lock screen and greeter
  show the "touch your key" message PAM sends, as polkit already did. Still to
  try with a key.
- [x] **Greeter** works under the real greetd (keep another way in). It takes
  the keyboard layout from systemd-localed, as niri does with an empty `xkb`
  section. `dist/greetd/enable.sh` switches it on, with the previous login
  screen as the fallback. It has the lock screen's earlier face.

## 3. Run it for real

Once Settings, sign-in and the greeter are done. Every day on the real
session will find bugs no nested session can.

- [x] `mise run install`. Switch over: `systemctl --user mask dms.service` (DMS
  starts through `niri.service.wants`), `systemctl --user enable
  triton.service`, log out and back in. Switch back: unmask `dms`, disable
  `triton`, and delete the `include optional=true "triton/index.kdl"` line at
  the end of `~/.config/niri/config.kdl` and the `triton/window-rules.kdl` one
  at the top. Triton's binds come after `dms/*.kdl`,
  so they win while both are included.
- [x] Real PAM in `triton lock`; suspend and resume; a shell restart while
  locked; and the greeter as the real login screen.
- [x] Fix what breaks, before anything below. Log each bug here as an item.
  - [x] Super shortcuts do nothing: niri keeps a `Mod+` bind from the user's
    files over Triton's `Super+` one.
  - [x] The overview has no wallpaper. The layer rule is in.
  - [x] Panels and Alt+Tab wait and then move too slowly.
  - [x] Wallpaper picker: an always empty Triton tab, every picture on the
    other, and a folder button that only opens Files. Do it as dux-shell does:
    the folder of the current wallpaper, and browsing to another.
  - [x] Very large pictures fail to decode as wallpapers.
  - [x] Bar: intelligent autohide (stays unless a window takes its place), and
    reveal as dux-shell does it.
  - [x] Reveal needed the pointer at the very edge: resting just short of it
    now reveals too, without opening on every pass.
  - [x] Keyboard backlight changes show no OSD.
  - [x] Quick Settings: power profile and Caffeinate tiles.
  - [x] Lock screen takes many seconds to appear, and the finger does nothing.
    The finger wait now runs in its own process, after the screen is locked.
  - [x] No fingerprint on the lock screen after a suspend: fprintd kept a dead
    copy of the reader, and the wait gave up after three quick failures. The
    wait now ends while the lid is closed and keeps trying.
  - [x] Background apps popover: no large title, only as wide as its icons,
    under its button rather than at the screen edge.
  - [x] GNOME and Qt apps do not take the shell's colours; callisto's matugen
    templates show what to theme.
  - [x] GTK apps look flat: no two tones as dux-shell had, no blur as callisto
    had.
  - [x] Notification popups: the blur rounded the tight bottom-right corner
    off.
  - [x] Greeter and niri messages show on the console around sign-in; they go
    to `journalctl -t triton-greeter` now.
  - [x] Quick Settings: a long device name runs out of the Sound tile and
    pushes its arrow away.
  - [x] Motion feels floaty: ease-out and short, nothing on keyboard actions,
    no overshoot, popovers from their button, press feedback.
  - [x] Workspace preview: the second window's card spills out of the panel.
  - [x] Opening the player, Quick Settings or notifications hides the focused
    window's name in the bar.
  - [x] Brightness down at the lowest step turns the display off.
  - [x] Settings is an app: a window, listed in the launcher.
  - [x] Power menu arrives abruptly: the app was swapped for blurred wallpaper
    at once.
  - [x] The power key acts only after being held a few seconds: nothing to do
    here. On the Zenbook UM3402YA no input device reports a tap, and a hold
    arrives as press and release at once, so the firmware holds it back.
  - [x] The greeter has no wallpaper: its copy has no extension, which the
    decoder went by.
  - [x] A red line shows on the console after sign-in: niri's start script
    draws systemd's `import-environment` warning. A session's output goes to
    `journalctl -t triton-session` now.
  - [x] Quick Settings repeated the bar's media controls; the row is gone.
  - [x] Settings ignores the window rules: Triton's own radius beat the
    floating one. It only floats it at a size now, and the user's rules win.
  - [x] Window rules: a better page and more of niri's options, such as no
    corner radius for tiled windows.
  - [x] Password prompt covers the whole screen; it should come up like the
    launcher. A password typed while the fingerprint reader has its turn was
    dropped.

## 4. Shell basics

- [x] **Bar layout:** clock pinned to the centre in Google Sans Flex, the
  player island to its left; `⋯` gets the bell's disc. Weather takes the right
  side with its own item. Still to see on the real session. Boards
  `BarLayout`, `BarClock`.
- [~] **Centre panel:** the clock and the player's text open one panel under
  the clock and switch in place; calendar and music views. Events and their
  dots come from calendar links added in Settings → Bar & Shell (Sid's choice
  over Evolution Data Server, which is not installed). Still to see on the
  real session with a real calendar (blocked on the real session, not code).
  Boards `CentrePanel`, `Calendar`.
- [~] **Weather:** the island and its view, Open-Meteo, settings in Bar &
  Shell (city search; automatic location opt-in). Board `Weather`. Still to see
  on the real session: choose a city, and try automatic location (blocked on
  the real session, not code).
- [x] **Shell icons to Phosphor** (ADR 0009): build the icon fonts from
  Phosphor in `dev/fonts/build.py`, map `icons.txt`, Bold under 20.
  Board `IconSets`.
- [~] **Lock screen** as redrawn after dux-shell 2.0. Boards `Lock`,
  `LockStates`. Still to see on the real lock: the fingerprint states, the
  player buttons, the layout code and the power menu (blocked on the real
  lock, not code).
- [x] **Key hints:** one glass strip under the launcher, power menu, switcher,
  wallpaper picker and clipboard. Board `KeyHints`.
- [~] **Window switcher shows the windows:** capture through niri's
  `ext-image-copy-capture` (a client in `triton-services`, textures from shm in
  the engine); no heading. Boards `WindowSwitcher`, `WindowSwitcherStates`.
  The cards and the hint strip are redone. The capture waits for niri: 26.04
  has neither protocol (they are on niri's main branch, for the next release),
  so this is blocked on niri.
- [x] **Quick Settings:** dark mode, VPN and airplane mode tiles (power profile
  and caffeine are in); output and input device pickers on the Sound page
  (they were there). VPN and airplane mode are not yet tried on the real radios.
- [x] **Notification clicks raise the app** (`ActivationToken` through
  xdg-activation); honour `DBusActivatable` and `Path=` when launching.
  Not yet seen with a real app on the real session.
- [x] **Failures show on screen** everywhere a user action can fail: actions
  and Settings writes say so as a notification. The copies kept for GTK apps
  through `gsettings` are only logged.

**Engine follow-ups** (`docs/engine-requests.md` says what to change)

- [x] Use `Presence::value` in `presence::surface`; centre the wallpaper
  shelf with `ScrollAlign::Center`; drop the switcher's 30 ms Alt debounce;
  check the lock appears without the 1 s wait. Still to try with a real
  keyboard: Alt+Tab holding Alt (`wtype` cannot stand in for it).

## 5. Sturdiness

- [x] Unit readiness (`Type=notify`); `triton doctor` that checks niri
  version, includes, PAM files, portals.
- [x] Watch `config.kdl` and Triton's own config for hand edits while running
  (niri's reloads are followed through its IPC; ours through inotify).
- [~] External monitor brightness (DDC) and keyboard backlight: sliders in
  Quick Settings. Still to try on the real session, the DDC one with an
  external monitor plugged in.
- [ ] Input methods (`text-input-v3`), accessibility baseline, translations.
- [x] CI running `mise run check`; a LICENSE. The workflow runs the same steps
  (`dev/ci.sh`) in a Fedora container; it passes there under podman and has not
  yet run on GitHub.

## Later

Lock screen media and notifications, unlock animation; greeter status and
the user's own wallpaper; switcher type-to-find and live
dynamic and per-display
wallpapers; overview chrome; screen recording; screenshot markup.

Drawn, for later: tray icons and CPU and memory (opt-in) in the bar's right
island (board `BarLayout`), a dock (board `Dock`) and Tailscale as a Quick Settings
tile and page, never in the bar (board `Tailscale`). Future, maybe: a notepad.

## Known risks

- **Window previews** need a niri with `ext-image-copy-capture` (in niri's
  main branch; check the installed release). Cards show app icons until then.
