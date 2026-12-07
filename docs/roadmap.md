# Roadmap

The goal: Sid uses Triton every day instead of dux-shell (DMS), on niri.
This file is the checklist. Work top to bottom, tick items as they land, and
keep it short: no history, no phases.

`[x]` done · `[~]` partly there (what is missing is said) · `[ ]` not started.

## What exists

Bar (workspaces, focused window, media, clock, status, tray, privacy chips),
Quick Settings (Wi-Fi, Bluetooth, sound, night light, brightness, volume),
launcher (apps, windows, commands, maths), notifications (toasts, center, Do
Not Disturb), OSD, media popover, clipboard history, screenshot card,
wallpaper picker and colours from the wallpaper (shell, GTK, niri), power
menu, Alt+Tab switcher, workspace preview, keyboard shortcuts cheatsheet (Super+/, in place of
niri's hotkey overlay), polkit agent, idle
(dim, blank, lock, suspend), night light, `triton lock` (PAM), `triton
greeter` (greetd), and a Settings window whose pages are mostly thin.

None of it has run as a real session yet.

## 1. Settings

Every Settings page, really configuring niri and the system. Niri settings are written to `~/.config/niri/triton/*.kdl`, like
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
  already binds. Super+/ opens a cheatsheet of the same binds, by group and
  searchable, in place of niri's hotkey overlay.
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
- [x] **Sound, more:** balance (kept when the volume changes),
  over-amplification to 150 % (`sound { over-amplify }`), input level meter
  while the page is up, speaker test per channel, alert volume (PipeWire's
  `route-settings` entry for the event role, as GNOME's). Still to hear on the
  real session; over-amplification covers the output only.
- [x] **Network, more:** proxy (`org.gnome.system.proxy`, as GNOME keeps
  it), wired on and off, IPv4/IPv6 method, address, gateway and DNS, and
  metered, for each connection in use (saved over D-Bus, then reapplied to the
  device as GNOME does), VPN import from `.ovpn` or WireGuard files found in
  Downloads or typed in (`nmcli connection import`). Read from the real
  NetworkManager; saving a connection and importing are still to try on the
  real session, wired with a port to try it on.
- [x] **Displays, more:** a numbered label on each screen while the Displays
  page is up, matching the numbered arrangement (`osdMonitorLabeler.js`);
  each kept arrangement is remembered for its set of screens
  (`triton/display-profiles.kdl`) and put back when that set connects again,
  as `monitors.xml` and dux do; remembered ones are listed to forget. Still to
  try with a second monitor.
- [x] **Mouse & touchpad, more:** primary button, scroll speed, middle-click
  paste, test area (GNOME `panels/mouse/`). Still to try on the real session.
- [x] **Power, more:** automatic suspend separately on battery and mains,
  automatic power saver at low battery (`cc-power-panel.c`); critical battery
  action (hibernate or power off, UPower `CriticalPowerAction`) with a warning;
  what is keeping the machine awake (logind inhibitors). The critical action
  is shown, not set: it is root's, in `UPower.conf`, as in GNOME.
- [x] **Screen off sooner once locked** (DMS `acPostLockMonitorTimeout` 60 s,
  `batteryPostLockMonitorTimeout` 300 s, which Sid uses).
- [x] **Privacy, more:** empty trash and temporary files after N days (GNOME
  `panels/privacy/`), done by the shell since gsd-housekeeping does not run
  under niri; camera and mic kill switch where the hardware has one (Sid's
  Zenbook has none: no input device reports `SW_CAMERA_LENS_COVER` or
  `SW_MUTE_DEVICE`, so nothing to show yet).
- [x] **About, more:** rename the device (`hostnamed`), firmware and kernel
  versions. Renaming asks polkit; still to try on the real session.
- [x] **Users, more:** automatic login (greetd `initial_session`, written
  through `pkexec`). Still to try on the real session.
- [x] **Printers** (CUPS): GNOME `panels/printers/`, dux `PrinterTab.qml`,
  `BuiltinPlugins/CupsWidget.qml`. Read with `lpstat`, changed through
  cups-pk-helper; network printers are added driverless. Still to try with a
  printer (none is set up here).
- [x] **Colour profiles** (ICC through colord): GNOME `panels/color/`, dux
  `Services/ICCService.qml`. A profile per screen on the Displays page, from
  the folders colord reads; its `vcgt` calibration goes into the gamma ramp
  under night light, as dux-shell does (niri does no colour management).
  Still to try on the real session.
- [ ] **Global shortcuts portal**, so apps (Discord, OBS) can register
  push-to-talk keys; niri has no backend for it (dux `GlobalShortcutsTab.qml`,
  `core/internal/server/globalshortcuts/`). Waiting on niri: its master grabs
  the portal's accelerators (`org.gnome.Shell` `GrabAccelerators`), but the
  installed 26.04 does not, so there is nothing to try against yet. Triton's
  part then is dux's: be `org.gnome.Settings.GlobalShortcutsProvider` and ask
  which keys an app gets.
- [ ] **Drawing tablet:** map to an output (niri `tablet { map-to-output }`,
  GNOME `panels/wacom/`), only with a tablet to try. None is connected here.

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
  screen as the fallback. It has the lock screen's face, and both open in
  the shell's colours over its wallpaper from the first frame: the shell
  keeps the picture, decoded to the screens' size, and its accent in
  `~/.local/state/triton` and `/var/lib/triton-greeter`.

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
  - [x] Bar: a long window title took the date, the battery figure and the
    weather with it, though only the left side was short of room. Only the
    side that runs out gives anything up now: the title first, then the
    player, then the date, battery figure and weather.
  - [x] The centre panel hung off-centre when the player or weather opened
    it; it hangs under the clock now.
  - [x] Ghostty kept dux-shell's last colours. Triton writes
    `ghostty/themes/triton` from the wallpaper's, moves a config off
    `dankcolors`, and sends running terminals SIGUSR2 to reload.
  - [x] Triton grew to 800 MB and more: every wallpaper tried in the picker
    stayed decoded at up to 4K. One no output shows or wants is forgotten now.
  - [x] System Monitor: memory for a process read under what Resources
    shows. It counts resident less shared, as GNOME's System Monitor does,
    and Triton's own swung by 100 MB within seconds, so two readings a moment
    apart differ. The bar's readings asked every temperature sensor every two
    seconds, the drive's taking 11 ms; they ask only the processor's now. A
    full process reading is about 40 ms, only while the Monitor or the
    readings panel is open.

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
- [x] **Shell icons to Phosphor**: build the icon fonts from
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

- [x] **Rename workspace** (Sid binds dux `workspace-rename`): a prompt that
  calls niri's `set-workspace-name` (`Alt+Shift+R`); an empty name unsets it.
  niri keeps the name until it restarts, as with dux.
- [x] **System readings in the bar** (dux `DBar/Widgets/SystemMonitor.qml`):
  processor (and its temperature), memory, graphics, network and disk space,
  each its own pill, warning past dux's limits; chosen in Settings → Bar.
  They share one popout: a tile per device picks its graph, its figures and
  the order of the programs under it, and a picked program can be ended.
  Read from `/proc` and `/sys` only while shown.
- [x] **Process list** (Sid binds dux `processlist`): the System Monitor
  window, an app like Settings, laid out as Resources is (`Ctrl+Alt+Delete`,
  `triton msg monitor [page]`). Processes: sort by any column, tree, all
  users, search; pause, priority, end, end tree, force quit and copy, with the
  picked one's details. Then a page per device, each with its graph in the
  sidebar: processor (a graph per logical CPU), memory, graphics, each drive
  (SMART health from UDisks2, its filesystems) and each network interface,
  and System, a report to copy.
- [x] **Caffeinate for a set time:** the tile's page in Quick Settings: 15
  minutes to 8 hours or until turned off, and stay awake with the lid closed
  (logind's lid inhibitor). The end is on the wall clock, so it holds across
  suspend, and it is kept across restarts.
- [x] **Do Not Disturb for a set time:** the notification centre's DND menu:
  1, 3 or 8 hours, until 8 AM, until turned off; the button says when it
  ends, and the time is kept across restarts.
- [x] **Power menu:** hold to confirm (Sid uses `powerActionConfirm`, 0.5 s);
  restart into firmware setup or another boot entry (logind
  `SetRebootToFirmwareSetup`, dux `Services/BootEntryService.qml`); before
  ending the session, list the apps inhibiting it and other signed-in users
  (`endSessionDialog.js`). Holding Enter or the pointer on log out, restart
  or shut down for 0.5 s does it at once; a tap still counts down. Up and
  Down on Restart pick firmware setup, a systemd-boot entry or an EFI entry
  (`efibootmgr --bootnext` through pkexec).
- [x] **Quick Settings, Bluetooth:** audio codec picker (SBC, AAC, LDAC, aptX)
  and the headset profile for the mic (dux `Details/BluetoothCodecSelector.qml`);
  trust, forget, battery in the list, pairing failed state
  (`Details/BluetoothDetail.qml`). A paired device's chevron opens it at
  length, in Quick Settings and Settings; codecs are the headset card's
  profiles (`pactl set-card-profile`), not dux's `wpexec` script.
- [x] **Quick Settings, Sound:** port picker (speakers, headphones, HDMI) and
  card profile (dux `Details/AudioPortSelector.qml`); mic level slider.
- [x] **Quick Settings, Wi-Fi:** share as a QR code, hotspot, "Log in to
  network" for captive portals (NetworkManager connectivity `PORTAL`),
  autoconnect, connection details (dux `Details/NetworkDetail.qml`,
  `Modules/Network/WifiQRCodeDialog.qml`).
  The network in use shows its band, rate, security and address, an
  autoconnect switch and Share; the hotspot is GNOME's (named after the
  machine, a random 8-letter key, reused once made).
- [x] **Privacy indicators:** camera and location (`status/camera.js`,
  `status/location.js`); stop sharing from the screencast chip
  (`status/remoteAccess.js`).
  The camera is read from `pw-dump --monitor` (a camera node running),
  location from GeoClue's `InUse`; the screencast chip's stop was there.
- [x] **More OSDs:** Caps Lock, Num Lock, audio output changed, airplane mode,
  Do Not Disturb, Caffeinate, touchpad toggled, power profile (Sid uses it),
  mic level (dux `Modules/OSD/`).
  Lock keys are read from `/sys/class/leds`; the rest show when they change
  outside Quick Settings. `triton msg caffeinate` and `triton msg touchpad`
  (niri's `off`, also a switch on the Mouse & Touchpad page) say so too.
- [x] **Notifications, more:** per-app rules (mute, urgency, hide from
  history; dux `NotificationRulesTab.qml`); keyboard navigation in the centre
  and a context menu with "turn off for this app"; "X is ready" when a window
  asks for attention (`windowAttentionHandler.js`).
  Per app (Settings and the centre's `⋯`, or `m`): off, banners, kept in the
  list, urgency. Arrow keys, Enter, Delete and `c` were already there.
- [x] **Event sounds:** notification, charger plugged in, volume change, low
  battery (dux `SoundsTab.qml`, `Services/AudioSoundPlayers.qml`).
  From GNOME's sound theme (inheriting down to freedesktop), played with
  `pw-play` at the alert volume; a switch each under Sound → Event sounds.
- [x] **Drives, more:** passphrase prompt for an encrypted (LUKS) drive, and
  the apps still using a drive on eject (`shellMountOperation.js`).
  The passphrase goes through the usual prompt (`Encrypted.Unlock`), and a
  busy drive's note names what holds it, read from `/proc`, with "Eject
  anyway". Still to try with a real encrypted stick.
- [ ] *(deferred by Sid)* **Launcher, more:** settings search, clipboard and power actions as
  results (Sid's DMS triggers `?`, `cb`, `pw`); emoji and symbols; files
  (look at fff, the fast fuzzy file finder, for the search, as Sid asked);
  unit and currency conversion; web search fallback; QR code from text (Sid's
  `qrg`) (dux `Modals/DLauncherV2/`).
- [x] **Media volume keys** reach the player's own volume (Sid binds dux
  `mpris increment/decrement`).
  `triton msg media volume-up` / `volume-down`, with a music-note level OSD.
- [x] **Bar:** scroll on the volume or brightness icon to change it,
  middle-click to mute.
  The pill scrolls the volume, its battery the brightness.

**Engine follow-ups**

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
- [x] The accessibility page: reduce motion, larger cursor, text scaling, high
  contrast, sticky keys, locate the pointer with Ctrl (GNOME
  `panels/universal-access/`, `locatePointer.js`; dux `AccessibilityTab.qml`).
  Kept in GNOME's keys so applications follow (high contrast, large text,
  scrollbars, cursor blinking, double-click delay, animations), Orca started
  when the screen reader is on, and niri's `focus-follows-mouse` for
  activating windows on hover. niri has no sticky, slow or bounce keys,
  mouse keys or pointer locating, so those are not offered.
- [x] Input methods (`text-input-v3`): Triton's text fields take the text an
  input method (fcitx5, IBus with Wayland support) commits. What it is still
  composing is not drawn inline; the input method's own popup shows it.
- [ ] Translations.
- [x] Headset plug-in prompt on combo jacks ("headphones, headset or
  microphone?", `audioDeviceSelection.js`): found from the card's ports as gvc
  does (headphones sharing an availability group with a microphone), asked
  with a note offering each, and answered by switching ports and defaults as
  gvc does. The note goes when the plug comes out. This laptop's jack tells
  headphones apart, so it has not been seen asking here.
- [x] Thunderbolt device authorisation through boltd (`status/thunderbolt.js`):
  a device that arrives unauthorised is enrolled when the session is unlocked
  and polkit allows `org.freedesktop.bolt.enroll` without a password;
  otherwise GNOME's note says why. GNOME's "probing" bar icon is left out.
  boltd is not installed here, so this is tested against a stand-in only.
- [x] Keyring password prompt (gcr system prompter, `components/keyring.js`):
  Triton owns `org.gnome.keyring.SystemPrompter`, so oo7-daemon (or
  gnome-keyring) asks for a keyring's password in Triton's prompt; the answer
  goes back sealed with gcr's `sx-aes-1` exchange. A new password is typed
  twice. gnome-keyring's "unlock automatically" choice is not offered.
- [x] Rotation lock tile on devices that rotate (`status/autoRotate.js`):
  niri does not rotate by itself, so Triton claims `iio-sensor-proxy`'s
  accelerometer and turns the built-in screen through niri's IPC as mutter
  does (the running setup only, never the config). The Auto rotate tile shows
  only with an accelerometer; the lock is kept in `[displays] rotation-lock`.
  This laptop has no accelerometer, so it has not been seen turning.
- [x] CI running `mise run check`; a LICENSE. The workflow runs the same steps
  (`dev/ci.sh`) in a Fedora container, with the toolchain, dnf and cargo cached.
- [x] Releases: every push to `master` publishes `rN` with the tarball from
  `dev/package.sh` and a provenance attestation; work happens on `dev`.
- [x] `triton init` for any distro, mutable or image-based: niri config
  (a thin starter over `triton/base.kdl`), theming prerequisites, the service;
  `--root` seeds an image's `/etc/skel` and enables it for every user.
- [x] Neptuno ships Triton from the latest release instead of DMS.

## 6. Performance & architecture

Audit findings to keep idle CPU near zero, 120 Hz interaction crisp, VRAM/RAM bounded, and incremental builds fast.

- [x] **D-Bus signal isolation, backpressure & readiness (`triton-services`):** track unique bus owners in `dbus::Changes`, restrict NM profile invalidation to NM events, raise `MessageStream` `max_queued` to 256, and ensure zbus object-server dispatch is listening before returning from `connect()` (fixes dropped polkit/NM/BlueZ/keyring prompts).
- [x] **Skip unchanged EGL renders & guard pointer flushes (`triton-engine`):** exit `present` before `eglMakeCurrent`/swap when `swap_damage` is `None` (advancing `prev_draw_list` only on swap success, with `commit_owed` for Wayland configures); skip `flush_app_commands` on 0-message pointer motion; skip no-op `resize_host` rebuffers.
- [x] **GPU batch culling, VAOs & draw-list reuse (`triton-engine`):** skip settled zero-alpha box quads (fixes table/picker glyph batch splitting), cull batches outside damage/empty scissor, use 3 persistent VAOs + cached uniforms/textures, pool/swap `DrawList` storage, and compare `RoundClip` in `edge_fade_eq`.
- [x] **Targeted redraws & no `SystemState::clone` (`triton`):** replace whole-`SystemState` cloning in `apply_updates` with per-update pre-images, gate `refresh_pictures` on image-affecting updates, make `Pictures::sync` $O(1)$ when idle, and narrow `RedrawAll` callers (`Stats`, `Processes`, `PictureReady`, clock, media tick) to affected surfaces.
- [~] **Sysmon & printers polling hygiene (`triton-services`):** `MissedTickBehavior::Skip` + `.reset()` on watch activation, pre-read CPU/drive chip exclusion honoring the 60 s drive cache, `cmdline` cached by `(pid, starttime, comm)` (skipping kernel threads), shared `/proc/stat` total ticks, and throttled `/proc/<pid>/fd` DRM sweeps (full sweep every 5 polls; known GPU clients + new PIDs every poll). Optional follow-up: gate bar stats collection by requested metrics/visibility.
- [x] **Clipboard proxy leak & transfer bounds (`triton-services`):** destroy/remove unselected, superseded, and `PrimarySelection` `DataOffer` proxies, single-flight incoming reads, async chunked outgoing pastes with 5 s stall timeout, and bounded pinned history (500 entries / 128 MiB).
- [~] **Bar media meter & layout measure caching (`triton`, `triton-kit`):** switched `level_meter` to paint-only translation (no per-frame layout/Taffy invalidation) and eliminated duplicate bar build+measure in `BarController::parts`. Optional follow-up: cache `BarController::parts` fit measurements across identical frames.
- [x] **Virtualized lists, icon/launcher bounds & wallpaper worker (`triton`, `triton-services`):** cached parsed `index.theme` files by mtime/size/inode, windowed System Monitor process rows with hoisted `columns(state)` and allocation-free sorting, reused launcher search scratch buffer + windowed icon decodes around selection (`32` rows), windowed wallpaper shelf thumbnails (`48` tiles), and replaced per-preview wallpaper threads with a single latest-wins `WallpaperDecoder` + per-output cover sizing.
- [x] **Atlas, text cache bounds & fast font startup (`triton-engine`):** isolated 1024² R8 `path_mask` atlas (`AtlasKind::{Text, Path}`) so charts never evict text glyphs, replaced `TextEngine`'s wholesale 512-run clear with incremental `trim_lru` + `blank_glyphs` cache, drained `ImageStore` texture deletions independently of swap, and switched `Runtime::new` to `TextEngine::embedded_only()` + background `"triton-fonts"` scan (~240 ms faster startup for shell/lock/greeter).
- [~] **Subprocess, startup & background cleanup (`triton-services`, `triton`):** cached parsed `pactl` lists + skipped redundant unmute calls, switched `pw-dump --monitor` to async `kill_on_drop` + `kill_on_drop` on `pactl`/`pw-metadata` (fixes orphaned helpers on service stop), started bus-independent services before D-Bus connect, per-feed calendar retry backoff, skipped no-op `niri validate` on startup, and blocked disabled `Housekeeper` on channel recv instead of hourly wakeups. Optional follow-up: non-blocking Settings I/O and debounced cross-output external theme sync.
- [x] **Slim `triton-design` & drop `tokens.json`:** deleted `tokens.json` and `serde_json` build/dev deps, replaced JSON codegen with plain Rust `const`s in `triton-design/src/tokens.rs`, and moved all 497 `component.*` metric constants into `triton-kit/src/metric.rs` and `triton/src/metric.rs` so UI metric edits stop rebuilding `triton-engine`.

## 7. Mercury OOBE & Installer

Built against Mercury's `mercury-install --json` backend and `systemd-homed` / OOBE plumbing. Reuses Triton's existing NetworkManager, `localed`, `timedated`, `fprintd`, `oo7` keyring prompter, and `triton greeter` infrastructure.

- [x] **`systemd-homed` client (`triton-services`):** talks to `org.freedesktop.home1` over D-Bus to list homes, create the first user (`storage=subvolume`, `memberOf=["wheel"]`, real name, password, avatar), update profile, and change password; merged into `triton greeter` people discovery and Settings → Users. Still to try on a real Mercury boot with `systemd-homed`.
- [x] **First-boot OOBE (`triton oobe [--mock]`):** launched by Mercury's `greetd-session` when `/run/mercury/oobe-active` is present (with automatic TUI fallback). Dynamic stepper: Welcome & keyboard (`localed`) → Wi-Fi (auto-skipped when already online) → timezone (`timedated`) → create account (`homed`) → optional fingerprint (`fprintd`, when reader present) → optional TPM2 auto-unlock & Secure Boot enrollment (when hardware/LUKS applies) → `mercury-oobe-finish --json` handoff; subtle notification when `mercury-flatpak-preinstall` finishes. Still to test end-to-end in a Mercury VM.
- [x] **Live ISO installer (`triton installer [--mock]`):** fullscreen 3-step flow driving Mercury's `mercury-install --json` contract: pick target disk (`list-disks --json`, whole-disk v1) + hostname → optional LUKS2 encryption toggle (off by default, passphrase input when on) + destructive confirmation → streaming install progress (`run --json`) → reboot (`systemctl reboot`). Supports `--mock` and headless `--snap --surface installer`. Still to test end-to-end in a Mercury live ISO VM.

## Later

Lock screen media and notifications, unlock animation; greeter status and
the user's own wallpaper; switcher type-to-find and live
dynamic and per-display
wallpapers; overview chrome; screen recording; screenshot markup.

Drawn, for later: tray icons and CPU and memory (opt-in) in the bar's right
island (board `BarLayout`), a dock (board `Dock`) and Tailscale as a Quick Settings
tile and page, never in the bar (board `Tailscale`). A notepad (Sid binds dux
`notepad toggle`). Rounded screen corners (dux `ScreenCorners`), a screen
colour picker, a software updates count for rpm-ostree and flatpak (dux
`Modules/SystemUpdate/`), wallpaper cycling, and wellbeing (screen time and
break reminders; GNOME `panels/wellbeing/`).

## Known risks

- **Window previews** need a niri with `ext-image-copy-capture` (in niri's
  main branch; check the installed release). Cards show app icons until then.
