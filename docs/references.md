# References

Triton copies behaviour from projects that have already worked these problems
out. Read the reference before building. `mise run refs` clones them, shallow
and read-only, into `refs/`:

| Path | What it is | Use it for |
|---|---|---|
| `refs/gnome-control-center` | GNOME Settings (C, `.blp` UI) | What each setting offers, its defaults, how editing works. `panels/<name>/` |
| `refs/gnome-shell` | GNOME Shell (JS) | Shell behaviour: quick settings, calendar, lock, login, OSD, notifications. `js/ui/`, `js/gdm/` |
| `refs/dux-shell` | dux-shell / DMS (QML and Go), Sid's current shell | How to do it **on niri**: which kdl file to write, which IPC call to make. UI in `quickshell/`, backend in `core/internal/` |
| `refs/callisto` | Sid's earlier Triton, in QuickShell for Hyprland. The shell is `shell/triton/`, its helpers `bin/callisto-*` | How Triton's own surfaces and Settings already behaved once (see below) |
| `refs/niri` | niri | Config syntax and semantics (`docs/wiki/Configuration:-*.md`), IPC (`docs/wiki/IPC.md`, `niri-ipc/src/lib.rs`) |

Sid's live DMS settings (`~/.config/DankMaterialShell/settings.json`) and niri
config (`~/.config/niri/config.kdl`, `~/.config/niri/dms/*.kdl`) show what he
actually uses. Read them; never write them.

## Division of labour

- **GNOME decides what a feature does**: which options exist, the defaults,
  the flow (for example, display changes revert after 20 s unless kept;
  shortcuts are edited by pressing the new keys in a dialog).
- **dux-shell decides how it talks to niri**: dux writes one include file per
  topic under `~/.config/niri/dms/` (`outputs.kdl`, `input.kdl`, `binds.kdl`,
  `layout.kdl`, `cursor.kdl`, `windowrules.kdl`). Triton does the same under
  `~/.config/niri/triton/` (ADR-0004).
- **The boards decide how it looks.** Where there is no board, use kit
  components the way the Settings window already does.
- Don't copy dux-shell's breadth (plugins, desktop widgets, multi-compositor
  support, per-widget theming knobs). Copy its niri plumbing.

## What callisto is good for

Read it beside GNOME and dux-shell, for behaviour and interaction. Its
compositor and apply code is Hyprland's, so niri plumbing still comes from
dux-shell. Paths are under `refs/callisto/`.

| Building | Read |
|---|---|
| Settings rows, pages, dropdown | `shell/triton/patterns/SettingRow.qml`, `SettingGroup.qml`, `primitives/Dropdown.qml` |
| Storing and applying settings | `bin/callisto-settingsd` (per-key validation, atomic writes, debounce), `scripts/test-settingsd.py` |
| Displays: try a mode, keep or revert | `shell/triton/surfaces/settings/DisplaySettings.qml`, `services/SettingsService.qml`, the trial in `callisto-settingsd` |
| Keyboard shortcuts: capture, conflicts, reset, custom | `shell/triton/services/ShortcutsService.qml`, `surfaces/settings/ShortcutRow.qml`, `ShortcutSettings.qml` |
| Settings search | `shell/triton/services/SettingsCatalog.qml` |
| Screen recording (Later) | `bin/callisto-shot`, `shell/triton/services/RecordState.qml` |

It has no display arrangement, shortcut search, layout list, calendar,
polkit prompt or fingerprint, and its Keyboard, Mouse, Windows, Users, Apps
and Notifications pages are minimal. It uses a 15 s revert; Triton uses
GNOME's 20 s. It updates the UI before a change is applied and often only logs
failures: don't copy that.

## Settings window: target pages

GNOME's panel list, trimmed to what is not a GNOME app, plus the niri pages
dux-shell has. This is the order of the sidebar.

| Page | Contents | GNOME | dux-shell | niri |
|---|---|---|---|---|
| Network | Wi-Fi (connect, forget, hidden, enterprise, password prompt), Ethernet, VPN on/off and import, airplane mode | `panels/network/` (`cc-wifi-panel.c`, `net-device-*`, `connection-editor/`) | `Settings/NetworkWifiTab.qml`, `NetworkVpnTab.qml`, `core/internal/server/network/` | |
| Bluetooth | Devices, pairing with PIN or passkey, forget | `panels/bluetooth/` | `Modals/BluetoothPairingModal.qml`, `core/internal/server/bluez/` | |
| Displays | Arrangement, resolution, refresh, scale, rotation, VRR, on/off, primary; confirm or revert; night light schedule and temperature | `panels/display/` (`cc-display-panel.c`, `cc-display-arrangement.c`, `cc-night-light-page.c`) | `Settings/DisplayConfigTab.qml`, `Settings/DisplayConfig/NiriOutputSettings.qml`, `Modals/DisplayConfirmationModal.qml`, `core/internal/config/niriwrite.go`, `GammaControlTab.qml` | `Configuration:-Outputs.md`; IPC `Request::Output` applies a change live |
| Sound | Output and input device, volumes, per-app volume, alert sound | `panels/sound/` | `Settings/AudioTab.qml`, `Services/AudioService.qml` | |
| Power | Power profile, battery health (charge limit), idle dim and blank, automatic suspend (battery and mains), lid and power button | `panels/power/` (`cc-power-panel.c`) | `Settings/PowerSleepTab.qml`, `BatteryTab.qml` | `Configuration:-Switch-Events.md` (lid) |
| Keyboard | Layouts (add, remove, order), switching shortcut, repeat delay and rate, Num Lock, Compose and Caps Lock options | `panels/keyboard/` (`cc-input-list-box.c`, `cc-input-chooser.c`, `cc-keyboard-panel.c`) | `Settings/KeyboardTab.qml`, `Services/KeyboardLayoutService.qml` | `Configuration:-Input.md` (`xkb`, `repeat-*`, `numlock`) |
| Keyboard shortcuts | Every bind, grouped and searchable; add a custom one, edit by pressing keys, remove, reset to default; conflict warning | `panels/keyboard/cc-keyboard-shortcut-*.c`, `cc-keyboard-manager.c` | `Settings/KeybindsTab.qml`, `KeybindEditorDialog.qml`, `KeybindRow.qml`, `core/internal/keybinds/providers/niri.go` (read, `SetBind`, `RemoveBind`, `ResetBind`) | `Configuration:-Key-Bindings.md`; `Configuration:-Include.md` (a later `binds` overrides the same key) |
| Mouse & touchpad | Speed, acceleration profile, natural scroll, tap to click, disable while typing, click and scroll method, primary button | `panels/mouse/` | `Settings/MouseTouchpadTab.qml` | `Configuration:-Input.md` (`touchpad`, `mouse`) |
| Windows | niri layout: gaps, focus ring, border, corner radius, default column width, centring; window rules | `panels/multitasking/` (for what belongs) | `Settings/CompositorLayoutTab.qml`, `WindowRulesTab.qml`, `WindowRuleEditorDialog.qml` | `Configuration:-Layout.md`, `Configuration:-Window-Rules.md` |
| Appearance | Wallpaper, light and dark with a schedule, accent, cursor theme and size, icon theme | `panels/background/` and `System > Appearance` | `ThemeColorsTab.qml`, `ThemeScheduleTab.qml` | `cursor` in `Configuration:-Miscellaneous.md` |
| Bar & shell | Bar mode and reveal delay, what the bar shows | | `Settings/DBarTab.qml` | |
| Notifications | Do Not Disturb, lock screen notifications, per-app on/off and banners | `panels/notifications/` | `NotificationsTab.qml`, `NotificationRulesTab.qml` | |
| Apps | Default apps, autostart | `panels/applications/`, `System > Default apps` | `DefaultAppsTab.qml`, `AutoStartTab.qml` | `spawn-at-startup` |
| Privacy & security | Screen lock delay, lock on suspend, fingerprint and security key sign-in | `panels/privacy/`, `panels/system/users/cc-fingerprint-*` | `Settings/LockScreenTab.qml`, `GreeterAuthTab.qml`, `core/internal/pam/` | |
| Users | Name, avatar, password, fingerprint enrollment | `panels/system/users/` | `UserAccountsTab.qml` | |
| Date & time, Region | Time zone (auto), 12/24 hour, language and formats | `panels/system/datetime/`, `panels/system/region/` | `TimeWeatherTab.qml`, `LocaleTab.qml` | |
| About | Device, OS, hardware, versions | `panels/system/about/` | `AboutTab.qml` | |

## Shell surfaces

| Area | GNOME Shell | dux-shell |
|---|---|---|
| Quick settings toggles | `js/ui/quickSettings.js`, `js/ui/status/*.js` (network, bluetooth, darkMode, nightLight, powerProfiles, volume, brightness, backgroundApps, rfkill) | `Modules/ControlCenter/` |
| Clock and calendar popover | `js/ui/dateMenu.js`, `js/ui/calendar.js` | `Modules/DankDash/` |
| Lock screen, fingerprint | `js/ui/unlockDialog.js`, `js/gdm/authPrompt.js`, `js/gdm/fingerprintManager.js`, `js/gdm/util.js` | `Modules/Lock/Pam.qml`, `Modules/Lock/LockSurface.qml`, `core/internal/pam/pam.go` |
| Login screen | `js/gdm/loginDialog.js`, `js/gdm/authPrompt.js` | `Services/GreeterService.qml`, `Modules/Settings/GreeterTab.qml` (the greetd UI itself is no longer in this tree) |
| Polkit prompt | `js/ui/components/polkitAgent.js` | `Modals/PolkitAuthModal.qml` |
| Network password prompt | `js/ui/components/networkAgent.js` | `Modals/WifiPasswordModal.qml` |
| Removable drives | `js/ui/components/autorunManager.js` | `Services/DriveService.qml`, `core/internal/server/drives/` |
| Keyboard layout indicator | `js/ui/status/keyboard.js` | `Services/KeyboardLayoutService.qml` |
| Notifications | `js/ui/messageTray.js`, `js/ui/notificationDaemon.js` | `Modules/Notifications/` |
| OSD | `js/ui/osdWindow.js` | `Modules/OSD/` |
| Power menu, end session | `js/ui/endSessionDialog.js` | `Modules/PowerMenu/` |
| Alt+Tab | `js/ui/altTab.js`, `js/ui/switcherPopup.js` | `Services/NiriService.qml` |
| Keyboard shortcut overlay | | `Modals/KeybindsModal.qml` |
| System Monitor window | Layout from the Resources app (`net.nokyan.Resources`, Flathub): a sidebar page per device with its graph | `Modules/ProcessList/`, `DBar/Widgets/SystemMonitor.qml` |
